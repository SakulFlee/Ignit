//! # Ignit Audio
//!
//! User guide: <https://ignit-gfx.gitlab.io/Ignit/audio/>
//!
//!
//! Backend-agnostic audio state for Ignit plus an optional Kira/cpal backend.
//!
//! The foundation types ([`AudioBusId`], [`AudioClipHandle`], [`AudioEvent`],
//! [`PlaybackSettings`], [`AudioSettings`], [`AudioDiagnostics`], [`AudioStatus`],
//! [`AudioError`]) compile without an audio device. The foundation also carries
//! [`analysis`], which builds bounded waveform peak envelopes and spectrograms
//! from decoded samples, and [`AudioInspection`], a shared preview and clip
//! analysis resource for editor and debug UI. The `kira` feature, enabled by
//! the facade's `audio` feature, adds `AudioEngine`, `AudioModule`, `AudioSystem`,
//! and `AudioAssets`, which own the output device, the mixer, and background
//! clip decoding plus analysis.
//!
//! Audio is opt-out: the facade enables `audio` by default. Build with default
//! features disabled to compile the engine without the audio backend.
//!
//! ## Frame contract
//!
//! `AudioModule` opens the backend once and installs the resources.
//! `AudioSystem` runs in the game schedule, polls clip loading, processes
//! [`AudioEvent`]s, applies [`AudioSettings`] to the mixer, and refreshes
//! [`AudioDiagnostics`]. A missing output device is non-fatal: the engine
//! reports [`AudioStatus::Unavailable`] and every command becomes a no-op, so a
//! game still runs on a headless machine.
//!
//! ## Playback
//!
//! Clip handles are paths under the asset root, so they can be created before a
//! device exists. Sending [`AudioEvent::Play`] starts a one-shot immediately or
//! queues it until its decode task finishes:
//!
//! ```text
//! events.send(AudioEvent::Play(
//!     AudioPlayRequest::new("Audio/room_enter.wav")
//!         .at(Point3::new(30.0, 2.0, 0.0))
//!         .on_bus(AudioBusId::Sfx),
//! ));
//! ```
//!
//! Entity-targeted playback (`.on_entity(entity)`) can later be paused,
//! resumed, seeked, or faded with the remaining [`AudioEvent`] variants.
//!
//! ## Spatial sources
//!
//! Add [`AudioListener`] to a camera entity, or rely on the `ActiveCamera`
//! resource. Add [`AudioSource`] plus a `Position` to an emitter; the system
//! creates a spatial track, applies distance attenuation and panning, and
//! writes an [`AudioPlayback`] snapshot each frame. Sources without a
//! position (or with `settings.spatial = false`) play on their bus without
//! spatialization.
//!
//! ## Volume model
//!
//! Public volume values are linear amplitudes in `0.0..=1.0`, where `1.0` is
//! unity gain. Kira works in decibels internally, so the backend converts once
//! at the boundary. A volume of `0.0` maps to silence, not to negative infinity.

pub mod analysis;
mod bus;
mod clip;
mod components;
mod debug_settings;
mod diagnostics;
mod error;
mod events;
mod inspection;
mod playback;
mod settings;
mod status;
mod zones;

#[cfg(feature = "kira")]
mod assets;
#[cfg(feature = "kira")]
mod debug;
#[cfg(feature = "kira")]
mod engine;
#[cfg(feature = "kira")]
mod hrtf;
#[cfg(feature = "kira")]
mod module;
#[cfg(feature = "kira")]
mod system;

pub use analysis::{
    AudioAnalysis, AudioAnalysisConfig, Spectrogram, WaveformEnvelope, analyze_samples,
    analyze_samples_with,
};
pub use bus::AudioBusId;
pub use clip::{AudioClipHandle, AudioClipState};
pub use components::{
    AudioListener, AudioOcclusionFactor, AudioPlayback, AudioPlaybackState, AudioSource,
};
pub use debug_settings::AudioDebugSettings;
pub use diagnostics::AudioDiagnostics;
pub use error::AudioError;
pub use events::{AudioEvent, AudioPlayRequest};
pub use inspection::{AudioAnalysisState, AudioInspection};
pub use playback::{Attenuation, HrtfQuality, HrtfSettings, PlaybackSettings};
pub use settings::AudioSettings;
pub use status::AudioStatus;
pub use zones::{
    AudioZone, AudioZoneAcoustics, AudioZoneEvent, AudioZoneEventKind, AudioZoneShape,
    AudioZoneState, AudioZoneTrigger, AudioZoneTriggerMode,
};

#[cfg(feature = "kira")]
pub use assets::AudioAssets;
#[cfg(feature = "kira")]
pub use debug::{AudioDebug, AudioDebugToggle};
#[cfg(feature = "kira")]
pub use engine::AudioEngine;
#[cfg(feature = "kira")]
pub use module::AudioModule;
#[cfg(feature = "kira")]
pub use system::AudioSystem;
