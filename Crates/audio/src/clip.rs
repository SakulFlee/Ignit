use std::fmt;
use std::sync::Arc;

/// Identifies an audio clip by its path under the asset root.
///
/// Handles are cheap to clone and can be created before the audio backend has
/// loaded the clip. The path is relative to `Assets/`, for example
/// `"Audio/room_ambience.wav"`.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct AudioClipHandle(Arc<str>);

impl AudioClipHandle {
    /// Creates a handle for an asset path.
    pub fn new(path: impl Into<Arc<str>>) -> Self {
        Self(path.into())
    }

    /// Returns the asset path.
    pub fn path(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for AudioClipHandle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.path())
    }
}

impl From<&str> for AudioClipHandle {
    fn from(value: &str) -> Self {
        Self::new(value)
    }
}

impl From<String> for AudioClipHandle {
    fn from(value: String) -> Self {
        Self::new(value)
    }
}

impl From<Arc<str>> for AudioClipHandle {
    fn from(value: Arc<str>) -> Self {
        Self(value)
    }
}

/// Loading state of an [`AudioClipHandle`].
#[derive(Clone, Debug, PartialEq)]
pub enum AudioClipState {
    /// The clip has not been requested yet.
    Unloaded,
    /// A decode task is in flight.
    Pending,
    /// The clip is decoded and ready to play.
    Loaded {
        /// Duration in seconds.
        duration: f64,
    },
    /// The clip could not be read or decoded.
    Failed {
        /// Human-readable reason reported by the loader.
        error: Arc<str>,
    },
}

impl AudioClipState {
    /// Returns whether the clip is ready to play.
    pub fn is_loaded(&self) -> bool {
        matches!(self, Self::Loaded { .. })
    }

    /// Returns whether loading failed.
    pub fn is_failed(&self) -> bool {
        matches!(self, Self::Failed { .. })
    }

    /// Returns the duration when the clip is loaded.
    pub fn duration(&self) -> Option<f64> {
        match self {
            Self::Loaded { duration } => Some(*duration),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handles_compare_by_path() {
        let a = AudioClipHandle::new("Audio/click.wav");
        let b = AudioClipHandle::from(String::from("Audio/click.wav"));
        assert_eq!(a, b);
        assert_eq!(a.path(), "Audio/click.wav");
        assert_eq!(a.to_string(), "Audio/click.wav");
    }

    #[test]
    fn state_helpers_match_the_variant() {
        assert!(!AudioClipState::Unloaded.is_loaded());
        assert!(!AudioClipState::Pending.is_loaded());
        let loaded = AudioClipState::Loaded { duration: 1.5 };
        assert!(loaded.is_loaded());
        assert_eq!(loaded.duration(), Some(1.5));
        let failed = AudioClipState::Failed {
            error: Arc::from("unsupported format"),
        };
        assert!(failed.is_failed());
        assert_eq!(failed.duration(), None);
    }
}
