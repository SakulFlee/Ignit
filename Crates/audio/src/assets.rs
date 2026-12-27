use std::io::Cursor;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};

use hashbrown::HashMap;
use kira::sound::static_sound::StaticSoundData;

use crate::analysis::{AudioAnalysis, AudioAnalysisConfig, analyze_samples_with};
use crate::inspection::{AudioAnalysisState, AudioInspection};
use crate::{AudioClipHandle, AudioClipState};

struct CachedClip {
    state: AudioClipState,
    data: Option<Arc<StaticSoundData>>,
    analysis: Option<Arc<AudioAnalysis>>,
}

struct DecodedClip {
    data: StaticSoundData,
    analysis: Arc<AudioAnalysis>,
}

struct DecodeResult {
    handle: AudioClipHandle,
    result: Result<DecodedClip, String>,
}

/// Decoded clip cache with background decoding.
///
/// The resource is stored in the ECS world by [`AudioModule`]. Requests are
/// decoded on the rayon pool and collected by [`AudioSystem`] each frame, so
/// the main thread never blocks on file I/O or codec work.
///
/// [`AudioModule`]: crate::AudioModule
/// [`AudioSystem`]: crate::AudioSystem
pub struct AudioAssets {
    cache: HashMap<AudioClipHandle, CachedClip>,
    receiver: Mutex<Receiver<DecodeResult>>,
    sender: Sender<DecodeResult>,
    loaded: usize,
    failed: usize,
}

impl Default for AudioAssets {
    fn default() -> Self {
        Self::new()
    }
}

impl AudioAssets {
    /// Creates an empty cache.
    pub fn new() -> Self {
        let (sender, receiver) = channel();
        Self {
            cache: HashMap::new(),
            receiver: Mutex::new(receiver),
            sender,
            loaded: 0,
            failed: 0,
        }
    }

    /// Requests a clip and returns its current state.
    ///
    /// Repeated requests for the same clip share one decode task.
    pub fn load(&mut self, handle: impl Into<AudioClipHandle>) -> AudioClipState {
        let handle = handle.into();
        if let Some(cached) = self.cache.get(&handle) {
            return cached.state.clone();
        }

        self.cache.insert(
            handle.clone(),
            CachedClip {
                state: AudioClipState::Pending,
                data: None,
                analysis: None,
            },
        );

        let sender = self.sender.clone();
        let path = handle.path().to_string();
        rayon::spawn(move || {
            let result = decode_path(&path).map(|data| DecodedClip {
                analysis: analyze_sound(&data),
                data,
            });
            let _ = sender.send(DecodeResult { handle, result });
        });

        AudioClipState::Pending
    }

    /// Preloads a clip without playing it.
    pub fn preload(&mut self, handle: impl Into<AudioClipHandle>) {
        let _ = self.load(handle);
    }

    /// Collects finished decode tasks. Call once per frame.
    pub fn poll(&mut self) {
        let mut results = Vec::new();
        {
            let receiver = match self.receiver.lock() {
                Ok(receiver) => receiver,
                Err(poisoned) => poisoned.into_inner(),
            };

            while let Ok(result) = receiver.try_recv() {
                results.push(result);
            }
        }

        for result in results {
            self.finish(result);
        }
    }

    /// Returns the decoded data when it is ready.
    pub fn get(&self, handle: &AudioClipHandle) -> Option<Arc<StaticSoundData>> {
        self.cache
            .get(handle)
            .and_then(|cached| cached.data.as_ref().map(Arc::clone))
    }

    /// Returns the current state of a clip.
    pub fn state(&self, handle: &AudioClipHandle) -> AudioClipState {
        self.cache
            .get(handle)
            .map_or(AudioClipState::Unloaded, |cached| cached.state.clone())
    }

    /// Returns the waveform and spectrogram analysis of a decoded clip.
    pub fn analysis(&self, handle: &AudioClipHandle) -> Option<Arc<AudioAnalysis>> {
        self.cache
            .get(handle)
            .and_then(|cached| cached.analysis.as_ref().map(Arc::clone))
    }

    /// Returns the shared inspection state of a known clip.
    ///
    /// Unknown or unloaded clips return `None`; a queued decode returns
    /// [`AudioAnalysisState::Pending`].
    pub fn analysis_state(&self, handle: &AudioClipHandle) -> Option<AudioAnalysisState> {
        let cached = self.cache.get(handle)?;
        Some(cached_analysis_state(cached))
    }

    pub(crate) fn sync_inspection(&self, inspection: &mut AudioInspection) {
        for (handle, cached) in &self.cache {
            inspection.set_clip_state(handle.clone(), cached_analysis_state(cached));
        }
    }

    /// Number of clips decoded successfully.
    pub fn loaded_count(&self) -> usize {
        self.loaded
    }

    /// Number of clips that failed to read or decode.
    pub fn failed_count(&self) -> usize {
        self.failed
    }

    /// Number of clips still decoding.
    pub fn pending_count(&self) -> usize {
        self.cache
            .values()
            .filter(|cached| matches!(cached.state, AudioClipState::Pending))
            .count()
    }

    /// Inserts already-decoded data. Test-only seam for exercising playback
    /// without an asset directory.
    #[cfg(test)]
    pub(crate) fn insert_loaded_for_test(
        &mut self,
        handle: AudioClipHandle,
        data: StaticSoundData,
    ) {
        let duration = data.duration().as_secs_f64();
        let analysis = analyze_sound(&data);
        self.cache.insert(
            handle,
            CachedClip {
                state: AudioClipState::Loaded { duration },
                data: Some(Arc::new(data)),
                analysis: Some(analysis),
            },
        );
        self.loaded += 1;
    }

    fn finish(&mut self, result: DecodeResult) {
        match result.result {
            Ok(decoded) => {
                let duration = decoded.data.duration().as_secs_f64();
                self.cache.insert(
                    result.handle,
                    CachedClip {
                        state: AudioClipState::Loaded { duration },
                        data: Some(Arc::new(decoded.data)),
                        analysis: Some(decoded.analysis),
                    },
                );
                self.loaded += 1;
            }
            Err(error) => {
                log::warn!(
                    "Could not load audio clip '{}': {error}",
                    result.handle.path()
                );
                self.cache.insert(
                    result.handle,
                    CachedClip {
                        state: AudioClipState::Failed {
                            error: error.into(),
                        },
                        data: None,
                        analysis: None,
                    },
                );
                self.failed += 1;
            }
        }
    }
}

fn cached_analysis_state(cached: &CachedClip) -> AudioAnalysisState {
    match &cached.state {
        AudioClipState::Loaded { .. } => cached
            .analysis
            .as_ref()
            .map_or(AudioAnalysisState::Pending, |analysis| {
                AudioAnalysisState::Ready(Arc::clone(analysis))
            }),
        AudioClipState::Failed { error } => AudioAnalysisState::Failed(Arc::clone(error)),
        AudioClipState::Unloaded | AudioClipState::Pending => AudioAnalysisState::Pending,
    }
}

fn analyze_sound(data: &StaticSoundData) -> Arc<AudioAnalysis> {
    let frames = &data.frames;
    Arc::new(analyze_samples_with(
        frames.len(),
        data.sample_rate,
        AudioAnalysisConfig::default(),
        |index| {
            let frame = &frames[index];
            (frame.left + frame.right) * 0.5
        },
    ))
}

fn decode_path(path: &str) -> Result<StaticSoundData, String> {
    let file_manager =
        ignit_file_manager::FileManager::global().map_err(|error| error.to_string())?;
    let bytes = file_manager
        .read_asset_bytes(path)
        .map_err(|error| error.to_string())?;
    decode_bytes(bytes)
}

fn decode_bytes(bytes: Vec<u8>) -> Result<StaticSoundData, String> {
    StaticSoundData::from_cursor(Cursor::new(bytes)).map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_send_sync<T: Send + Sync>() {}

    fn mono_wav(samples: &[i16], sample_rate: u32) -> Vec<u8> {
        let data_len = (samples.len() * 2) as u32;
        let mut out = Vec::with_capacity(44 + data_len as usize);
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&(36 + data_len).to_le_bytes());
        out.extend_from_slice(b"WAVE");
        out.extend_from_slice(b"fmt ");
        out.extend_from_slice(&16u32.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes()); // PCM
        out.extend_from_slice(&1u16.to_le_bytes()); // mono
        out.extend_from_slice(&sample_rate.to_le_bytes());
        out.extend_from_slice(&(sample_rate * 2).to_le_bytes());
        out.extend_from_slice(&2u16.to_le_bytes());
        out.extend_from_slice(&16u16.to_le_bytes());
        out.extend_from_slice(b"data");
        out.extend_from_slice(&data_len.to_le_bytes());
        for sample in samples {
            out.extend_from_slice(&sample.to_le_bytes());
        }
        out
    }

    #[test]
    fn decoded_wav_reports_its_duration() {
        let bytes = mono_wav(&[0, 1000, -1000, 0], 8_000);
        let data = decode_bytes(bytes).expect("valid WAV");
        assert!((data.duration().as_secs_f64() - 0.0005).abs() < 1e-6);
    }

    #[test]
    fn corrupt_data_is_reported_as_an_error() {
        assert!(decode_bytes(vec![0, 1, 2, 3]).is_err());
    }

    #[test]
    fn assets_are_send_and_sync() {
        assert_send_sync::<AudioAssets>();
    }

    #[test]
    fn unknown_clips_are_unloaded() {
        let assets = AudioAssets::new();
        let handle = AudioClipHandle::new("Audio/missing.wav");
        assert_eq!(assets.state(&handle), AudioClipState::Unloaded);
        assert!(assets.get(&handle).is_none());
        assert!(assets.analysis_state(&handle).is_none());
    }

    #[test]
    fn decoded_clip_analysis_syncs_to_shared_inspection() {
        let frames: Arc<[kira::Frame]> = (0..2_048)
            .map(|index| {
                let sample = (index as f32 / 8_000.0 * 440.0 * std::f32::consts::TAU).sin() * 0.5;
                kira::Frame {
                    left: sample,
                    right: sample,
                }
            })
            .collect::<Vec<_>>()
            .into();
        let data = StaticSoundData {
            sample_rate: 8_000,
            frames,
            settings: kira::sound::static_sound::StaticSoundSettings::default(),
            slice: None,
        };
        let handle = AudioClipHandle::new("Audio/tone.wav");
        let mut assets = AudioAssets::new();
        assets.insert_loaded_for_test(handle.clone(), data);

        let analysis = assets.analysis(&handle).expect("analysis");
        assert_eq!(analysis.waveform.buckets(), 64);
        assert!(analysis.waveform.peak() > 0.4);
        assert!(matches!(
            assets.analysis_state(&handle),
            Some(AudioAnalysisState::Ready(_))
        ));

        let mut inspection = AudioInspection::new();
        inspection.set_preview(Some(handle.clone()));
        assets.sync_inspection(&mut inspection);
        let revision = inspection.revision();
        assets.sync_inspection(&mut inspection);
        assert_eq!(inspection.revision(), revision, "unchanged sync is stable");
        assert_eq!(
            inspection.preview().map(AudioClipHandle::path),
            Some("Audio/tone.wav")
        );
        assert!(inspection.analysis(&handle).is_some());
    }
}
