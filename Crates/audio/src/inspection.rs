//! Shared audio inspection state for editors and debug UIs.
//!
//! [`AudioInspection`] is an ECS resource installed by `AudioModule`. It
//! exposes the clip currently previewed by an editor and the analysis state of
//! decoded clips, using only foundation types so editor and debug UI crates do
//! not depend on Kira. The backend refreshes clip states from its decode cache;
//! editors publish the active preview clip through [`AudioInspection::set_preview`].

use std::collections::HashMap;
use std::sync::Arc;

use crate::{AudioAnalysis, AudioClipHandle};

/// Analysis state of one audio clip.
#[derive(Clone, Debug)]
pub enum AudioAnalysisState {
    /// The clip is queued or still decoding.
    Pending,
    /// Analysis is ready to render.
    Ready(Arc<AudioAnalysis>),
    /// The clip could not be decoded.
    Failed(Arc<str>),
}

impl AudioAnalysisState {
    /// Returns the analysis when it is ready.
    pub fn analysis(&self) -> Option<Arc<AudioAnalysis>> {
        match self {
            Self::Ready(analysis) => Some(Arc::clone(analysis)),
            Self::Pending | Self::Failed(_) => None,
        }
    }

    /// Returns the decode error when the clip failed.
    pub fn error(&self) -> Option<&str> {
        match self {
            Self::Failed(error) => Some(error.as_ref()),
            Self::Pending | Self::Ready(_) => None,
        }
    }
}

fn same_state(a: &AudioAnalysisState, b: &AudioAnalysisState) -> bool {
    match (a, b) {
        (AudioAnalysisState::Pending, AudioAnalysisState::Pending) => true,
        (AudioAnalysisState::Ready(a), AudioAnalysisState::Ready(b)) => Arc::ptr_eq(a, b),
        (AudioAnalysisState::Failed(a), AudioAnalysisState::Failed(b)) => a == b,
        _ => false,
    }
}

/// Shared preview and clip-analysis resource for editor and debug UI.
///
/// The resource is installed by `AudioModule`. When the module is absent the
/// resource is absent too, so UI code treats visualization as unavailable and
/// preview actions remain safe no-ops. `revision` changes whenever the preview
/// or a clip's analysis state changes, letting UI code invalidate cached
/// document content cheaply.
#[derive(Clone, Debug, Default)]
pub struct AudioInspection {
    preview: Option<AudioClipHandle>,
    clips: HashMap<AudioClipHandle, AudioAnalysisState>,
    revision: u64,
}

impl AudioInspection {
    /// Creates an empty inspection resource.
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns the clip currently previewed by an editor, if any.
    pub fn preview(&self) -> Option<&AudioClipHandle> {
        self.preview.as_ref()
    }

    /// Sets or clears the previewed clip.
    ///
    /// Returns `true` when the value changed.
    pub fn set_preview(&mut self, clip: Option<AudioClipHandle>) -> bool {
        if self.preview == clip {
            return false;
        }
        self.preview = clip;
        self.bump();
        true
    }

    /// Returns the analysis state of `clip`, if the clip is known.
    pub fn state(&self, clip: &AudioClipHandle) -> Option<&AudioAnalysisState> {
        self.clips.get(clip)
    }

    /// Returns the analysis of `clip` when it is ready.
    pub fn analysis(&self, clip: &AudioClipHandle) -> Option<Arc<AudioAnalysis>> {
        self.clips.get(clip).and_then(AudioAnalysisState::analysis)
    }

    /// Updates the analysis state of `clip`.
    ///
    /// Repeated updates with the same pending state or the same analysis
    /// allocation do not bump [`Self::revision`].
    pub fn set_clip_state(&mut self, clip: AudioClipHandle, state: AudioAnalysisState) -> bool {
        if self
            .clips
            .get(&clip)
            .is_some_and(|current| same_state(current, &state))
        {
            return false;
        }
        self.clips.insert(clip, state);
        self.bump();
        true
    }

    /// Monotonic counter bumped whenever the preview or any clip state changes.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    fn bump(&mut self) {
        self.revision = self.revision.wrapping_add(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::{AudioAnalysisConfig, analyze_samples};

    fn analysis() -> Arc<AudioAnalysis> {
        Arc::new(analyze_samples(
            &[0.0, 0.5, -0.5, 0.0],
            8_000,
            AudioAnalysisConfig::default(),
        ))
    }

    #[test]
    fn preview_and_clip_state_bump_revision_only_on_change() {
        let mut inspection = AudioInspection::new();
        let clip = AudioClipHandle::new("Audio/room.ogg");
        assert_eq!(inspection.revision(), 0);
        assert!(inspection.preview().is_none());

        assert!(inspection.set_preview(Some(clip.clone())));
        assert_eq!(
            inspection.preview().map(AudioClipHandle::path),
            Some("Audio/room.ogg")
        );
        let revision = inspection.revision();
        assert!(!inspection.set_preview(Some(clip.clone())));
        assert_eq!(inspection.revision(), revision);

        assert!(inspection.set_clip_state(clip.clone(), AudioAnalysisState::Pending));
        let revision = inspection.revision();
        assert!(!inspection.set_clip_state(clip.clone(), AudioAnalysisState::Pending));
        assert_eq!(inspection.revision(), revision);
        assert!(inspection.analysis(&clip).is_none());

        let ready = analysis();
        assert!(
            inspection.set_clip_state(clip.clone(), AudioAnalysisState::Ready(Arc::clone(&ready)))
        );
        let revision = inspection.revision();
        assert!(
            !inspection.set_clip_state(clip.clone(), AudioAnalysisState::Ready(Arc::clone(&ready)))
        );
        assert_eq!(inspection.revision(), revision);
        assert!(inspection.analysis(&clip).is_some());

        assert!(inspection.set_clip_state(
            clip.clone(),
            AudioAnalysisState::Failed(Arc::from("bad codec"))
        ));
        assert_eq!(
            inspection.state(&clip).and_then(AudioAnalysisState::error),
            Some("bad codec")
        );
        assert!(inspection.set_preview(None));
        assert!(inspection.preview().is_none());
    }

    #[test]
    fn unknown_clips_have_no_state() {
        let inspection = AudioInspection::default();
        let clip = AudioClipHandle::new("Audio/missing.ogg");
        assert!(inspection.state(&clip).is_none());
        assert!(inspection.analysis(&clip).is_none());
    }
}
