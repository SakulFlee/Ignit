use std::fmt;

/// The state of the audio backend.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum AudioStatus {
    /// An output device is open and the mixer is running.
    Active,
    /// The backend was not started, usually because the enclosing module was
    /// created with `AudioModule::disabled()`.
    #[default]
    Disabled,
    /// The backend failed to start. Audio commands are no-ops, but the game
    /// keeps running.
    Unavailable {
        /// Human-readable reason reported by the backend.
        reason: String,
    },
}

impl AudioStatus {
    /// Returns whether the mixer is running.
    pub fn is_active(&self) -> bool {
        matches!(self, Self::Active)
    }

    /// Returns the failure reason when the backend is unavailable.
    pub fn reason(&self) -> Option<&str> {
        match self {
            Self::Unavailable { reason } => Some(reason),
            Self::Active | Self::Disabled => None,
        }
    }
}

impl fmt::Display for AudioStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Active => f.write_str("active"),
            Self::Disabled => f.write_str("disabled"),
            Self::Unavailable { reason } => write!(f, "unavailable: {reason}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_helpers_match_the_variant() {
        assert!(AudioStatus::Active.is_active());
        assert!(!AudioStatus::Disabled.is_active());
        let unavailable = AudioStatus::Unavailable {
            reason: "no device".into(),
        };
        assert!(!unavailable.is_active());
        assert_eq!(unavailable.reason(), Some("no device"));
        assert_eq!(unavailable.to_string(), "unavailable: no device");
    }
}
