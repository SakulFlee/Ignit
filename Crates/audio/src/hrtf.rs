//! Binaural HRTF rendering for spatial sources.
//!
//! The built-in profiles are compact spherical subsets of the measured SADIE II
//! D1/KU100 dataset, stored as HRIR spheres in the `hrtf` crate's binary format.
//! A custom profile can point at another HRIR sphere in the same format.
//!
//! `hrtf::HrtfProcessor` performs the overlap-save FFT convolution. The effect
//! reads the listener-relative direction from lock-free state and feeds the
//! processor through preallocated input, output, history, and FIFO buffers.
//! `init` parses and resamples the profile and plans the FFTs on the calling
//! thread; `process` performs only fixed-buffer arithmetic.

use std::io::Cursor;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

use cgmath::Point3;
use glam::{Quat, Vec3};
use hrtf::{HrirSphere, HrtfContext, HrtfProcessor};
use ignit_file_manager::FileManager;
use kira::Frame;
use kira::effect::Effect;
use kira::info::Info;

use crate::HrtfSettings;

/// Native sample rate of the bundled SADIE II profiles.
const PROFILE_SAMPLE_RATE: u32 = 48_000;
/// Processing block fed to the overlap-save convolution. It is one sample above
/// Kira's default 128-frame buffer so the padded FFT lengths stay smooth.
const PROCESS_BLOCK_FRAMES: usize = 129;
/// Size of the fixed output FIFO. One block of priming preserves a constant
/// processing latency, and one extra block covers the in-flight block.
const OUTPUT_FIFO_FRAMES: usize = PROCESS_BLOCK_FRAMES * 2 + 2;

const SADIE_LOW: &[u8] = include_bytes!("../assets/sadie-low.hrir");
const SADIE_MEDIUM: &[u8] = include_bytes!("../assets/sadie-medium.hrir");
const SADIE_HIGH: &[u8] = include_bytes!("../assets/sadie-high.hrir");

/// Lock-free listener-relative direction shared between the game thread and
/// the audio callback.
///
/// Writers publish a coherent `(right, up, front)` vector through a sequence
/// lock built from atomics; readers never block.
#[derive(Debug)]
struct HrtfControl {
    sequence: AtomicU64,
    right: AtomicU32,
    up: AtomicU32,
    front: AtomicU32,
}

impl Default for HrtfControl {
    fn default() -> Self {
        Self::new()
    }
}

impl HrtfControl {
    fn new() -> Self {
        Self {
            sequence: AtomicU64::new(0),
            right: AtomicU32::new(0.0_f32.to_bits()),
            up: AtomicU32::new(0.0_f32.to_bits()),
            front: AtomicU32::new(1.0_f32.to_bits()),
        }
    }

    fn set(&self, direction: Vec3) {
        let direction = direction.normalize_or_zero();
        let direction = if direction.length_squared() > 1.0e-8 {
            direction
        } else {
            Vec3::Z
        };
        let sequence = self.sequence.load(Ordering::Relaxed);
        self.sequence
            .store(sequence.wrapping_add(1), Ordering::Release);
        self.right.store(direction.x.to_bits(), Ordering::Relaxed);
        self.up.store(direction.y.to_bits(), Ordering::Relaxed);
        self.front.store(direction.z.to_bits(), Ordering::Relaxed);
        self.sequence
            .store(sequence.wrapping_add(2), Ordering::Release);
    }

    fn get(&self) -> Vec3 {
        for _ in 0..4 {
            let before = self.sequence.load(Ordering::Acquire);
            if before & 1 != 0 {
                continue;
            }
            let direction = Vec3::new(
                f32::from_bits(self.right.load(Ordering::Relaxed)),
                f32::from_bits(self.up.load(Ordering::Relaxed)),
                f32::from_bits(self.front.load(Ordering::Relaxed)),
            );
            std::sync::atomic::fence(Ordering::Acquire);
            if self.sequence.load(Ordering::Relaxed) == before {
                return direction;
            }
        }
        Vec3::new(
            f32::from_bits(self.right.load(Ordering::Relaxed)),
            f32::from_bits(self.up.load(Ordering::Relaxed)),
            f32::from_bits(self.front.load(Ordering::Relaxed)),
        )
    }
}

/// Game-thread handle for updating an HRTF effect's listening direction.
#[derive(Clone, Debug)]
pub(crate) struct HrtfHandle {
    control: Arc<HrtfControl>,
}

impl HrtfHandle {
    fn new(control: Arc<HrtfControl>) -> Self {
        Self { control }
    }

    fn set_direction(&self, direction: Vec3) {
        self.control.set(direction);
    }
}

/// Converts a `Rotation` quaternion from the engine camera basis (+X forward,
/// +Y up, +Z right) to Kira's listener basis (+X right, +Y up, -Z forward).
pub(crate) fn listener_orientation(orientation: Quat) -> Quat {
    orientation * Quat::from_rotation_y(-std::f32::consts::FRAC_PI_2)
}

/// Converts a source position and listener pose into the listener-local
/// `(right, up, front)` direction used by the HRIR sphere.
pub(crate) fn listener_relative_direction(
    source: Point3<f32>,
    listener_position: Vec3,
    listener_orientation: Quat,
) -> Vec3 {
    let source = Vec3::new(source.x, source.y, source.z);
    let world_direction = (source - listener_position).normalize_or_zero();
    let local = listener_orientation.conjugate() * world_direction;
    // Engine camera basis: +X forward, +Y up, +Z right.
    // HRIR sphere basis: +X right, +Y up, +Z front.
    Vec3::new(local.z, local.y, local.x)
}

pub(crate) fn update_direction(
    handle: &HrtfHandle,
    source: Point3<f32>,
    listener: Option<(Vec3, Quat)>,
) {
    let Some((listener_position, orientation)) = listener else {
        return;
    };
    handle.set_direction(listener_relative_direction(
        source,
        listener_position,
        orientation,
    ));
}

#[derive(Clone, Debug)]
enum ProfileSource {
    Builtin(crate::HrtfQuality),
    Bytes(Arc<[u8]>),
}

impl ProfileSource {
    fn bytes(&self) -> &[u8] {
        match self {
            Self::Builtin(crate::HrtfQuality::Low) => SADIE_LOW,
            Self::Builtin(crate::HrtfQuality::Medium) => SADIE_MEDIUM,
            Self::Builtin(crate::HrtfQuality::High) => SADIE_HIGH,
            Self::Bytes(bytes) => bytes,
        }
    }
}

/// Creates an HRTF Kira effect when `settings` can produce a usable profile.
///
/// Invalid custom profiles log a warning and return `None`, letting the
/// spatial track keep Kira's panning fallback.
pub(crate) fn create_hrtf_effect(settings: &HrtfSettings) -> Option<(Box<dyn Effect>, HrtfHandle)> {
    let profile = if let Some(path) = settings.profile.as_deref() {
        let bytes = read_profile(path)?;
        if let Err(error) = HrirSphere::new(Cursor::new(bytes.as_ref()), PROFILE_SAMPLE_RATE) {
            log::warn!("Could not load HRTF profile '{path}': {error:?}");
            return None;
        }
        ProfileSource::Bytes(bytes)
    } else {
        ProfileSource::Builtin(settings.quality)
    };
    let control = Arc::new(HrtfControl::new());
    let handle = HrtfHandle::new(Arc::clone(&control));
    Some((Box::new(HrtfEffect::new(profile, control)), handle))
}

fn read_profile(path: &str) -> Option<Arc<[u8]>> {
    let bytes = FileManager::global()
        .ok()
        .and_then(|manager| manager.read_asset_bytes(path).ok())
        .or_else(|| std::fs::read(path).ok());
    match bytes {
        Some(bytes) => Some(Arc::from(bytes)),
        None => {
            log::warn!("Could not read HRTF profile '{path}'");
            None
        }
    }
}

/// Fixed-capacity FIFO used to hold processed blocks until their output slots.
struct FrameRing {
    frames: Vec<Frame>,
    head: usize,
    len: usize,
}

impl FrameRing {
    fn new(capacity: usize) -> Self {
        Self {
            frames: vec![Frame::ZERO; capacity],
            head: 0,
            len: 0,
        }
    }

    fn push(&mut self, frame: Frame) {
        debug_assert!(self.len < self.frames.len());
        if self.len >= self.frames.len() {
            return;
        }
        let tail = (self.head + self.len) % self.frames.len();
        self.frames[tail] = frame;
        self.len += 1;
    }

    fn pop(&mut self) -> Frame {
        if self.len == 0 {
            return Frame::ZERO;
        }
        let frame = self.frames[self.head];
        self.head = (self.head + 1) % self.frames.len();
        self.len -= 1;
        frame
    }
}

struct HrtfEffect {
    profile: ProfileSource,
    control: Arc<HrtfControl>,
    processor: Option<HrtfProcessor>,
    mono: Vec<f32>,
    output: Vec<(f32, f32)>,
    history: Vec<f32>,
    input_len: usize,
    output_fifo: FrameRing,
    last_direction: Vec3,
    target_direction: Vec3,
}

impl HrtfEffect {
    fn new(profile: ProfileSource, control: Arc<HrtfControl>) -> Self {
        Self {
            profile,
            control,
            processor: None,
            mono: Vec::new(),
            output: Vec::new(),
            history: Vec::new(),
            input_len: 0,
            output_fifo: FrameRing::new(OUTPUT_FIFO_FRAMES),
            last_direction: Vec3::new(0.0, 0.0, 1.0),
            target_direction: Vec3::new(0.0, 0.0, 1.0),
        }
    }

    fn rebuild(&mut self, sample_rate: u32) {
        self.processor = None;
        self.input_len = 0;
        let sphere = match HrirSphere::new(Cursor::new(self.profile.bytes()), sample_rate) {
            Ok(sphere) => sphere,
            Err(error) => {
                log::warn!("Could not initialize HRTF profile at {sample_rate} Hz: {error:?}");
                return;
            }
        };
        let taps = sphere.len();
        if taps < 2 {
            log::warn!("HRTF profile has an empty impulse response; bypassing");
            return;
        }
        let processor = HrtfProcessor::new(sphere, PROCESS_BLOCK_FRAMES);
        self.history = vec![0.0; 2 * (taps - 1)];
        self.mono = vec![0.0; PROCESS_BLOCK_FRAMES];
        self.output = vec![(0.0, 0.0); PROCESS_BLOCK_FRAMES];
        self.output_fifo = FrameRing::new(OUTPUT_FIFO_FRAMES);
        for _ in 0..PROCESS_BLOCK_FRAMES {
            self.output_fifo.push(Frame::ZERO);
        }
        let direction = self.control.get();
        self.last_direction = direction;
        self.target_direction = direction;
        self.processor = Some(processor);
    }

    fn process_frames(&mut self, input: &mut [Frame]) {
        if self.processor.is_none() {
            return;
        }
        for frame in input.iter_mut() {
            self.mono[self.input_len] = (frame.left + frame.right) * 0.5;
            self.input_len += 1;
            if self.input_len == PROCESS_BLOCK_FRAMES {
                self.output.fill((0.0, 0.0));
                let processor = self.processor.as_mut().expect("processor present");
                processor.process_samples(HrtfContext {
                    source: &self.mono,
                    output: &mut self.output,
                    new_sample_vector: to_hrtf(self.target_direction),
                    prev_sample_vector: to_hrtf(self.last_direction),
                    new_gain: 1.0,
                    prev_gain: 1.0,
                    history: &mut self.history,
                });
                for &(left, right) in &self.output {
                    self.output_fifo.push(Frame { left, right });
                }
                self.last_direction = self.target_direction;
                self.input_len = 0;
            }
            let output = self.output_fifo.pop();
            frame.left = output.left;
            frame.right = output.right;
        }
    }
}

fn to_hrtf(direction: Vec3) -> hrtf::Vec3 {
    hrtf::Vec3::new(direction.x, direction.y, direction.z)
}

impl Effect for HrtfEffect {
    fn init(&mut self, sample_rate: u32, _internal_buffer_size: usize) {
        self.rebuild(sample_rate);
    }

    fn on_change_sample_rate(&mut self, sample_rate: u32) {
        self.rebuild(sample_rate);
    }

    fn on_start_processing(&mut self) {
        self.target_direction = self.control.get();
    }

    fn process(&mut self, input: &mut [Frame], _dt: f64, _info: &Info) {
        self.process_frames(input);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn effect(quality: crate::HrtfQuality, sample_rate: u32) -> (HrtfEffect, HrtfHandle) {
        let control = Arc::new(HrtfControl::new());
        let handle = HrtfHandle::new(Arc::clone(&control));
        let mut effect = HrtfEffect::new(ProfileSource::Builtin(quality), control);
        effect.init(sample_rate, 128);
        (effect, handle)
    }

    fn render_impulse(effect: &mut HrtfEffect, blocks: usize) -> Vec<Frame> {
        let mut result = Vec::with_capacity(blocks * 128);
        for block in 0..blocks {
            let mut frames = vec![Frame::ZERO; 128];
            if block == 0 {
                frames[0] = Frame {
                    left: 1.0,
                    right: 1.0,
                };
            }
            effect.on_start_processing();
            effect.process_frames(&mut frames);
            result.extend_from_slice(&frames);
        }
        result
    }

    fn channel_energy(frames: &[Frame]) -> (f32, f32) {
        let left: f32 = frames.iter().map(|frame| frame.left * frame.left).sum();
        let right: f32 = frames.iter().map(|frame| frame.right * frame.right).sum();
        (left, right)
    }

    #[test]
    fn builtin_profiles_are_directional_left_and_right() {
        let (mut right, right_handle) = effect(crate::HrtfQuality::Medium, PROFILE_SAMPLE_RATE);
        right_handle.set_direction(Vec3::X);
        let right_frames = render_impulse(&mut right, 24);
        let (right_left, right_right) = channel_energy(&right_frames);
        assert!(
            right_right > right_left * 1.25,
            "right source should favor the right ear: {right_left} vs {right_right}"
        );

        let (mut left, left_handle) = effect(crate::HrtfQuality::Medium, PROFILE_SAMPLE_RATE);
        left_handle.set_direction(Vec3::NEG_X);
        let left_frames = render_impulse(&mut left, 24);
        let (left_left, left_right) = channel_energy(&left_frames);
        assert!(
            left_left > left_right * 1.25,
            "left source should favor the left ear: {left_left} vs {left_right}"
        );
    }

    fn response_difference(a: &[Frame], b: &[Frame]) -> f32 {
        a.iter()
            .zip(b.iter())
            .map(|(a, b)| {
                let dl = a.left - b.left;
                let dr = a.right - b.right;
                dl * dl + dr * dr
            })
            .sum()
    }

    #[test]
    fn front_rear_and_elevated_directions_produce_distinct_cues() {
        let render = |direction: Vec3| {
            let (mut effect, handle) = effect(crate::HrtfQuality::High, PROFILE_SAMPLE_RATE);
            handle.set_direction(direction);
            render_impulse(&mut effect, 24)
        };
        let front = render(Vec3::Z);
        let rear = render(Vec3::NEG_Z);
        let left = render(Vec3::NEG_X);
        let right = render(Vec3::X);

        assert!(
            response_difference(&front, &rear) > 1.0e-4,
            "front and rear responses should differ"
        );
        assert!(
            response_difference(&left, &right) > 1.0e-4,
            "left and right responses should differ"
        );
        let (front_left, front_right) = channel_energy(&front);
        let symmetry = (front_left - front_right).abs() / (front_left + front_right);
        assert!(
            symmetry < 0.25,
            "front source should be close to centered: {front_left} vs {front_right}"
        );
    }

    #[test]
    fn effect_handles_arbitrary_block_lengths_and_preserves_state() {
        let (mut effect, handle) = effect(crate::HrtfQuality::Low, 48_000);
        handle.set_direction(Vec3::X);
        let mono_capacity = effect.mono.capacity();
        let output_capacity = effect.output.capacity();
        let history_capacity = effect.history.capacity();
        let fifo_capacity = effect.output_fifo.frames.capacity();
        for length in [1, 17, 128, 3, 129, 96] {
            let mut block = vec![Frame::from_mono(0.1); length];
            effect.on_start_processing();
            effect.process_frames(&mut block);
            assert!(
                block
                    .iter()
                    .all(|frame| frame.left.is_finite() && frame.right.is_finite())
            );
        }
        assert_eq!(effect.mono.capacity(), mono_capacity);
        assert_eq!(effect.output.capacity(), output_capacity);
        assert_eq!(effect.history.capacity(), history_capacity);
        assert_eq!(effect.output_fifo.frames.capacity(), fifo_capacity);
    }

    #[test]
    fn builtin_profiles_create_effects() {
        for quality in [
            crate::HrtfQuality::Low,
            crate::HrtfQuality::Medium,
            crate::HrtfQuality::High,
        ] {
            let settings = HrtfSettings::new().with_enabled(true).with_quality(quality);
            assert!(
                create_hrtf_effect(&settings).is_some(),
                "built-in {quality:?} profile should be available"
            );
        }
    }

    #[test]
    fn invalid_profile_falls_back() {
        let settings = HrtfSettings::new()
            .with_enabled(true)
            .with_profile("/definitely/missing/profile.hrir");
        assert!(create_hrtf_effect(&settings).is_none());
    }

    #[test]
    fn listener_direction_maps_camera_axes_to_right_up_front() {
        let source = Point3::new(1.0, 0.0, 0.0);
        let direction = listener_relative_direction(source, Vec3::ZERO, Quat::IDENTITY);
        // A source along engine forward (+X) is in front (+Z) of the head.
        assert!((direction - Vec3::Z).length() < 1.0e-5);

        let source = Point3::new(0.0, 0.0, 1.0);
        let direction = listener_relative_direction(source, Vec3::ZERO, Quat::IDENTITY);
        // A source along engine right (+Z) is to the right (+X) of the head.
        assert!((direction - Vec3::X).length() < 1.0e-5);
    }

    #[test]
    fn listener_orientation_maps_camera_axes_to_kira_axes() {
        let ecs = Quat::from_rotation_y(std::f32::consts::FRAC_PI_2);
        let kira = listener_orientation(ecs);
        let forward = kira * Vec3::NEG_Z;
        let right = kira * Vec3::X;
        assert!((forward - Vec3::NEG_Z).length() < 1.0e-5);
        assert!((right - Vec3::X).length() < 1.0e-5);
    }

    #[test]
    fn listener_orientation_rotates_relative_direction() {
        // Engine yaw +90 degrees turns forward (+X) into world -Z.
        let source = Point3::new(0.0, 0.0, -1.0);
        let direction = listener_relative_direction(
            source,
            Vec3::ZERO,
            Quat::from_rotation_y(std::f32::consts::FRAC_PI_2),
        );
        assert!((direction - Vec3::Z).length() < 1.0e-5);
    }

    #[test]
    #[ignore = "benchmark; run with --release --ignored --nocapture"]
    fn hrtf_cpu_cost_benchmark() {
        use std::time::Instant;

        let sample_rate = 48_000_u32;
        let seconds = 5.0_f64;
        let frames = (sample_rate as f64 * seconds) as usize;
        for quality in [
            crate::HrtfQuality::Low,
            crate::HrtfQuality::Medium,
            crate::HrtfQuality::High,
        ] {
            let (mut effect, handle) = effect(quality, sample_rate);
            handle.set_direction(Vec3::new(0.4, 0.3, 0.8));
            let mut block = vec![Frame::from_mono(0.1); 128];
            effect.on_start_processing();
            effect.process_frames(&mut block);
            let started = Instant::now();
            let mut remaining = frames;
            while remaining > 0 {
                let length = remaining.min(128);
                let mut block = vec![Frame::from_mono(0.1); length];
                effect.on_start_processing();
                effect.process_frames(&mut block);
                remaining -= length;
            }
            let elapsed = started.elapsed().as_secs_f64();
            let realtime_percent = elapsed / seconds * 100.0;
            println!(
                "{quality:?}: {:.3} ms per 1 s of audio ({realtime_percent:.2}% of one core per voice)",
                elapsed / seconds * 1000.0
            );
        }
    }
}
