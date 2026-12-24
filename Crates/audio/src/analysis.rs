//! Lightweight, backend-independent audio visualization analysis.
//!
//! The helpers in this module turn mono samples into a bounded waveform peak
//! envelope and a small linear-frequency spectrogram. They have no dependency
//! on the Kira backend or an output device, so UI and editor crates can render
//! the result from the shared [`AudioInspection`](crate::AudioInspection)
//! resource without depending on backend types.
//!
//! Output sizes are clamped, so a caller asking for huge dimensions still gets
//! a compact result. The indexed-input entry point avoids allocating a copy of
//! decoded audio: the backend can pass a closure over its cached frames.

use std::f32::consts::TAU;

/// Default number of waveform peak-envelope buckets.
pub const DEFAULT_WAVEFORM_BUCKETS: usize = 64;
/// Default number of spectrogram time columns.
pub const DEFAULT_SPECTROGRAM_COLUMNS: usize = 48;
/// Default number of linear spectrogram frequency bins.
pub const DEFAULT_SPECTROGRAM_BINS: usize = 16;
/// Default spectrogram window length in frames.
pub const DEFAULT_SPECTROGRAM_WINDOW: usize = 256;

/// Maximum waveform buckets produced by one analysis.
pub const MAX_WAVEFORM_BUCKETS: usize = 512;
/// Maximum spectrogram columns produced by one analysis.
pub const MAX_SPECTROGRAM_COLUMNS: usize = 256;
/// Maximum spectrogram frequency bins produced by one analysis.
pub const MAX_SPECTROGRAM_BINS: usize = 64;
/// Maximum spectrogram window length in frames.
pub const MAX_SPECTROGRAM_WINDOW: usize = 1024;
const MIN_SPECTROGRAM_WINDOW: usize = 16;
const SPECTROGRAM_DB_FLOOR: f32 = 60.0;

/// Dimensions used when analyzing decoded audio.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AudioAnalysisConfig {
    /// Number of waveform peak-envelope buckets.
    pub waveform_buckets: usize,
    /// Number of spectrogram time columns.
    pub spectrogram_columns: usize,
    /// Number of linear frequency bins from DC to Nyquist.
    pub spectrogram_bins: usize,
    /// Short-time analysis window length in frames.
    pub spectrogram_window: usize,
}

impl Default for AudioAnalysisConfig {
    fn default() -> Self {
        Self {
            waveform_buckets: DEFAULT_WAVEFORM_BUCKETS,
            spectrogram_columns: DEFAULT_SPECTROGRAM_COLUMNS,
            spectrogram_bins: DEFAULT_SPECTROGRAM_BINS,
            spectrogram_window: DEFAULT_SPECTROGRAM_WINDOW,
        }
    }
}

/// Per-bucket minimum and maximum waveform amplitudes.
///
/// The vectors have the same length. A bucket covers a contiguous slice of the
/// source frames, and its values are raw sample amplitudes (normally within
/// `-1.0..=1.0`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WaveformEnvelope {
    /// Minimum sample in each bucket.
    pub minimums: Vec<f32>,
    /// Maximum sample in each bucket.
    pub maximums: Vec<f32>,
}

impl WaveformEnvelope {
    /// Number of envelope buckets.
    pub fn buckets(&self) -> usize {
        self.minimums.len().min(self.maximums.len())
    }

    /// Largest absolute amplitude across every bucket.
    pub fn peak(&self) -> f32 {
        self.maximums
            .iter()
            .zip(self.minimums.iter())
            .fold(0.0_f32, |peak, (maximum, minimum)| {
                peak.max(maximum.abs()).max(minimum.abs())
            })
    }
}

/// Compact short-time spectrogram.
///
/// Magnitudes are column-major: column `c` and bin `b` live at
/// `magnitudes[c * bins + b]`. Values are normalized to `0.0..=1.0` on a
/// 60 dB scale relative to the loudest cell. Bin 0 is DC and the last bin is
/// Nyquist.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Spectrogram {
    /// Number of time columns.
    pub columns: usize,
    /// Number of frequency bins per column.
    pub bins: usize,
    /// Normalized column-major magnitudes.
    pub magnitudes: Vec<f32>,
}

impl Spectrogram {
    /// Returns the normalized magnitude for `column` and `bin`.
    pub fn magnitude(&self, column: usize, bin: usize) -> f32 {
        if column >= self.columns || bin >= self.bins {
            return 0.0;
        }
        self.magnitudes
            .get(column * self.bins + bin)
            .copied()
            .unwrap_or(0.0)
    }
}

/// Waveform and spectrogram summary of one decoded clip.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AudioAnalysis {
    /// Sample rate of the analyzed audio in Hz.
    pub sample_rate: u32,
    /// Clip duration in seconds.
    pub duration_seconds: f64,
    /// Peak envelope used for waveform rendering.
    pub waveform: WaveformEnvelope,
    /// Short-time frequency content used for spectrogram rendering.
    pub spectrogram: Spectrogram,
}

/// Analyzes a slice of mono samples.
///
/// This is a convenience wrapper around [`analyze_samples_with`].
///
/// ```
/// use ignit_audio::{AudioAnalysisConfig, analyze_samples};
///
/// let samples = vec![0.0_f32; 1024];
/// let analysis = analyze_samples(&samples, 48_000, AudioAnalysisConfig::default());
/// assert_eq!(analysis.waveform.buckets(), 64);
/// assert_eq!(analysis.spectrogram.columns, 48);
/// assert_eq!(analysis.spectrogram.bins, 16);
/// ```
pub fn analyze_samples(
    samples: &[f32],
    sample_rate: u32,
    config: AudioAnalysisConfig,
) -> AudioAnalysis {
    analyze_samples_with(samples.len(), sample_rate, config, |index| samples[index])
}

/// Analyzes mono frames supplied by `mono_sample` on demand.
///
/// Only indices below `frame_count` are requested. The function never copies
/// the source clip, which lets the audio backend analyze decoded Kira frames
/// in place.
pub fn analyze_samples_with<F>(
    frame_count: usize,
    sample_rate: u32,
    config: AudioAnalysisConfig,
    mono_sample: F,
) -> AudioAnalysis
where
    F: Fn(usize) -> f32,
{
    let duration_seconds = if sample_rate == 0 {
        0.0
    } else {
        frame_count as f64 / sample_rate as f64
    };
    AudioAnalysis {
        sample_rate,
        duration_seconds,
        waveform: build_waveform(frame_count, config.waveform_buckets, &mono_sample),
        spectrogram: build_spectrogram(frame_count, sample_rate, config, &mono_sample),
    }
}

fn finite_sample(sample: f32) -> f32 {
    if sample.is_finite() { sample } else { 0.0 }
}

fn build_waveform<F>(
    frame_count: usize,
    requested_buckets: usize,
    mono_sample: &F,
) -> WaveformEnvelope
where
    F: Fn(usize) -> f32,
{
    if frame_count == 0 || requested_buckets == 0 {
        return WaveformEnvelope::default();
    }
    let buckets = requested_buckets.min(MAX_WAVEFORM_BUCKETS).min(frame_count);
    let mut minimums = Vec::with_capacity(buckets);
    let mut maximums = Vec::with_capacity(buckets);
    for bucket in 0..buckets {
        let start = ((bucket as u128 * frame_count as u128) / buckets as u128) as usize;
        let end = (((bucket + 1) as u128 * frame_count as u128) / buckets as u128) as usize;
        let mut minimum = f32::INFINITY;
        let mut maximum = f32::NEG_INFINITY;
        for index in start..end {
            let sample = finite_sample(mono_sample(index));
            minimum = minimum.min(sample);
            maximum = maximum.max(sample);
        }
        minimums.push(if minimum.is_finite() { minimum } else { 0.0 });
        maximums.push(if maximum.is_finite() { maximum } else { 0.0 });
    }
    WaveformEnvelope { minimums, maximums }
}

fn build_spectrogram<F>(
    frame_count: usize,
    sample_rate: u32,
    config: AudioAnalysisConfig,
    mono_sample: &F,
) -> Spectrogram
where
    F: Fn(usize) -> f32,
{
    if frame_count == 0 || sample_rate == 0 || config.spectrogram_columns == 0 {
        return Spectrogram::default();
    }
    let columns = config
        .spectrogram_columns
        .min(MAX_SPECTROGRAM_COLUMNS)
        .min(frame_count);
    let bins = config.spectrogram_bins.min(MAX_SPECTROGRAM_BINS);
    if columns == 0 || bins == 0 {
        return Spectrogram::default();
    }
    let window = config
        .spectrogram_window
        .clamp(MIN_SPECTROGRAM_WINDOW, MAX_SPECTROGRAM_WINDOW);

    let hann: Vec<f32> = (0..window)
        .map(|index| {
            let phase = TAU * index as f32 / (window - 1) as f32;
            0.5 - 0.5 * phase.cos()
        })
        .collect();

    let nyquist = sample_rate as f32 * 0.5;
    let bin_step = if bins > 1 {
        nyquist / (bins - 1) as f32
    } else {
        0.0
    };
    let mut twiddles = vec![(0.0_f32, 0.0_f32); bins * window];
    for bin in 0..bins {
        let frequency = bin as f32 * bin_step;
        for index in 0..window {
            let angle = -TAU * frequency * index as f32 / sample_rate as f32;
            twiddles[bin * window + index] = (angle.cos(), angle.sin());
        }
    }

    let mut windowed = vec![0.0_f32; window];
    let mut magnitudes = vec![0.0_f32; columns * bins];
    let mut peak = 0.0_f32;
    for column in 0..columns {
        let center = ((column as f32 + 0.5) * frame_count as f32 / columns as f32).floor() as isize;
        let start = center - (window as isize / 2);
        for index in 0..window {
            let source = start + index as isize;
            let sample = if source >= 0 && (source as usize) < frame_count {
                finite_sample(mono_sample(source as usize))
            } else {
                0.0
            };
            windowed[index] = sample * hann[index];
        }
        for bin in 0..bins {
            let offset = bin * window;
            let mut real = 0.0_f32;
            let mut imaginary = 0.0_f32;
            for index in 0..window {
                let (cosine, sine) = twiddles[offset + index];
                real += windowed[index] * cosine;
                imaginary += windowed[index] * sine;
            }
            let magnitude = (real * real + imaginary * imaginary).sqrt();
            magnitudes[column * bins + bin] = magnitude;
            peak = peak.max(magnitude);
        }
    }

    if peak > 1.0e-6 {
        for magnitude in &mut magnitudes {
            let relative = (*magnitude / peak).max(1.0e-6);
            let decibels = 20.0 * relative.log10();
            *magnitude = ((decibels + SPECTROGRAM_DB_FLOOR) / SPECTROGRAM_DB_FLOOR).clamp(0.0, 1.0);
        }
    } else {
        magnitudes.fill(0.0);
    }

    Spectrogram {
        columns,
        bins,
        magnitudes,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waveform_buckets_track_min_and_max_per_slice() {
        let samples = [0.1, -0.2, 0.3, -0.4, 0.5, 0.6, -0.7, -0.8];
        let config = AudioAnalysisConfig {
            waveform_buckets: 4,
            spectrogram_columns: 4,
            spectrogram_bins: 4,
            spectrogram_window: 16,
        };
        let analysis = analyze_samples(&samples, 8_000, config);
        assert_eq!(analysis.waveform.buckets(), 4);
        assert_eq!(analysis.waveform.minimums, vec![-0.2, -0.4, 0.5, -0.8]);
        assert_eq!(analysis.waveform.maximums, vec![0.1, 0.3, 0.6, -0.7]);
        assert!((analysis.waveform.peak() - 0.8).abs() < 1.0e-6);
        assert_eq!(analysis.sample_rate, 8_000);
        assert!((analysis.duration_seconds - 0.001).abs() < 1.0e-9);
    }

    #[test]
    fn empty_input_has_no_visualization_cells() {
        let analysis = analyze_samples(&[], 44_100, AudioAnalysisConfig::default());
        assert_eq!(analysis.waveform.buckets(), 0);
        assert_eq!(analysis.spectrogram.columns, 0);
        assert_eq!(analysis.spectrogram.bins, 0);
        assert!(analysis.spectrogram.magnitudes.is_empty());
        assert_eq!(analysis.spectrogram.magnitude(0, 0), 0.0);
    }

    #[test]
    fn sine_wave_fills_waveform_peaks_and_lands_in_expected_bin() {
        let sample_rate = 8_000;
        let bins = 16;
        let target_bin = 3;
        let frequency = target_bin as f32 * (sample_rate as f32 * 0.5) / (bins - 1) as f32;
        let samples: Vec<f32> = (0..4_096)
            .map(|index| (TAU * frequency * index as f32 / sample_rate as f32).sin() * 0.5)
            .collect();
        let config = AudioAnalysisConfig {
            waveform_buckets: 16,
            spectrogram_columns: 8,
            spectrogram_bins: bins,
            spectrogram_window: 256,
        };
        let analysis = analyze_samples(&samples, sample_rate, config);
        assert_eq!(analysis.waveform.buckets(), 16);
        assert!(analysis.waveform.maximums.iter().all(|value| *value > 0.45));
        assert!(
            analysis
                .waveform
                .minimums
                .iter()
                .all(|value| *value < -0.45)
        );
        assert_eq!(analysis.spectrogram.columns, 8);
        assert_eq!(analysis.spectrogram.bins, bins);
        assert_eq!(analysis.spectrogram.magnitudes.len(), 8 * bins);
        for column in 0..8 {
            let peak_bin = (0..bins)
                .max_by(|a, b| {
                    analysis
                        .spectrogram
                        .magnitude(column, *a)
                        .total_cmp(&analysis.spectrogram.magnitude(column, *b))
                })
                .expect("bins");
            assert_eq!(peak_bin, target_bin, "column {column}");
            assert!(
                analysis.spectrogram.magnitude(column, target_bin) > 0.9,
                "column {column} should be normalized near one"
            );
        }
        let off_bin = analysis.spectrogram.magnitude(0, 0);
        assert!(
            off_bin < 0.5,
            "DC leakage should stay below the tone: {off_bin}"
        );
    }

    #[test]
    fn silent_input_produces_a_flat_waveform_and_zero_spectrogram() {
        let samples = vec![0.0_f32; 2_048];
        let analysis = analyze_samples(&samples, 8_000, AudioAnalysisConfig::default());
        assert!(analysis.waveform.maximums.iter().all(|value| *value == 0.0));
        assert!(analysis.waveform.minimums.iter().all(|value| *value == 0.0));
        assert!(
            analysis
                .spectrogram
                .magnitudes
                .iter()
                .all(|value| *value == 0.0)
        );
    }

    #[test]
    fn oversized_config_is_clamped_to_bounded_outputs() {
        let samples = vec![0.25_f32; 2_048];
        let config = AudioAnalysisConfig {
            waveform_buckets: usize::MAX,
            spectrogram_columns: usize::MAX,
            spectrogram_bins: usize::MAX,
            spectrogram_window: usize::MAX,
        };
        let analysis = analyze_samples(&samples, 48_000, config);
        assert_eq!(analysis.waveform.buckets(), MAX_WAVEFORM_BUCKETS);
        assert_eq!(analysis.spectrogram.columns, MAX_SPECTROGRAM_COLUMNS);
        assert_eq!(analysis.spectrogram.bins, MAX_SPECTROGRAM_BINS);
        assert_eq!(
            analysis.spectrogram.magnitudes.len(),
            MAX_SPECTROGRAM_COLUMNS * MAX_SPECTROGRAM_BINS
        );
    }

    #[test]
    fn non_finite_samples_are_treated_as_silence() {
        let samples = [f32::NAN, f32::INFINITY, -0.5, 0.5];
        let config = AudioAnalysisConfig {
            waveform_buckets: 1,
            ..AudioAnalysisConfig::default()
        };
        let analysis = analyze_samples(&samples, 8_000, config);
        assert_eq!(analysis.waveform.minimums, vec![-0.5]);
        assert_eq!(analysis.waveform.maximums, vec![0.5]);
        assert!(
            analysis
                .spectrogram
                .magnitudes
                .iter()
                .all(|value| value.is_finite())
        );
    }
}
