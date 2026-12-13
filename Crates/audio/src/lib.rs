//! # Ignit Audio
//!
//! Backend-agnostic audio state for Ignit plus an optional Kira/cpal backend.
//!
//! The foundation types ([`AudioBusId`], [`AudioSettings`], [`AudioDiagnostics`],
//! [`AudioStatus`], [`AudioError`]) compile without an audio device. The `kira`
//! feature, enabled by the facade's `audio` feature, adds `AudioEngine`,
//! `AudioModule`, and `AudioSystem`, which own the output device and the
//! mixer.
//!
//! Audio is opt-out: the facade enables `audio` by default. Build with default
//! features disabled to compile the engine without the audio backend.
//!
//! ## Frame contract
//!
//! `AudioModule` opens the backend once and installs the resources.
//! `AudioSystem` runs in the game schedule, applies [`AudioSettings`] to the
//! mixer, and refreshes [`AudioDiagnostics`]. A missing output device is
//! non-fatal: the engine reports [`AudioStatus::Unavailable`] and every command
//! becomes a no-op, so a game still runs on a headless machine.
//!
//! ## Volume model
//!
//! Public volume values are linear amplitudes in `0.0..=1.0`, where `1.0` is
//! unity gain. Kira works in decibels internally, so the backend converts once
//! at the boundary. A volume of `0.0` maps to silence, not to negative infinity.

mod bus;
mod diagnostics;
mod error;
mod settings;
mod status;

#[cfg(feature = "kira")]
mod engine;
#[cfg(feature = "kira")]
mod module;
#[cfg(feature = "kira")]
mod system;

pub use bus::AudioBusId;
pub use diagnostics::AudioDiagnostics;
pub use error::AudioError;
pub use settings::AudioSettings;
pub use status::AudioStatus;

#[cfg(feature = "kira")]
pub use engine::AudioEngine;
#[cfg(feature = "kira")]
pub use module::AudioModule;
#[cfg(feature = "kira")]
pub use system::AudioSystem;
