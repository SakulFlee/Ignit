use std::fmt;
use std::sync::Arc;

/// Identifies a mixer bus.
///
/// The built-in buses have fixed names and no allocation. [`AudioBusId::Custom`]
/// creates a bus on demand the first time a volume is set for it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum AudioBusId {
    /// The master output. It is the root of the mixer and cannot be removed.
    Master,
    /// Long-running music.
    Music,
    /// Gameplay sound effects.
    Sfx,
    /// Interface clicks and notifications.
    Ui,
    /// Looping ambience and environmental beds.
    Ambient,
    /// Dialogue and voice-over.
    Voice,
    /// A caller-defined bus, created on first use.
    Custom(Arc<str>),
}

impl AudioBusId {
    /// The built-in buses in mixer order.
    pub const BUILTIN: [Self; 6] = [
        Self::Master,
        Self::Music,
        Self::Sfx,
        Self::Ui,
        Self::Ambient,
        Self::Voice,
    ];

    /// Creates a custom bus id.
    pub fn custom(name: impl Into<Arc<str>>) -> Self {
        Self::Custom(name.into())
    }

    /// Returns the stable mixer name of this bus.
    pub fn name(&self) -> &str {
        match self {
            Self::Master => "master",
            Self::Music => "music",
            Self::Sfx => "sfx",
            Self::Ui => "ui",
            Self::Ambient => "ambient",
            Self::Voice => "voice",
            Self::Custom(name) => name,
        }
    }

    /// Returns whether this is one of the built-in buses.
    pub fn is_builtin(&self) -> bool {
        !matches!(self, Self::Custom(_))
    }

    /// Parses a built-in bus name, falling back to a custom bus.
    pub fn from_name(name: impl Into<Arc<str>>) -> Self {
        let name = name.into();
        match &*name {
            "master" => Self::Master,
            "music" => Self::Music,
            "sfx" => Self::Sfx,
            "ui" => Self::Ui,
            "ambient" => Self::Ambient,
            "voice" => Self::Voice,
            _ => Self::Custom(name),
        }
    }
}

impl fmt::Display for AudioBusId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

impl From<&str> for AudioBusId {
    fn from(value: &str) -> Self {
        Self::from_name(value)
    }
}

impl From<String> for AudioBusId {
    fn from(value: String) -> Self {
        Self::from_name(value)
    }
}

impl From<Arc<str>> for AudioBusId {
    fn from(value: Arc<str>) -> Self {
        Self::from_name(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_names_round_trip() {
        for bus in AudioBusId::BUILTIN {
            assert!(bus.is_builtin());
            assert_eq!(AudioBusId::from_name(bus.name()), bus);
        }
    }

    #[test]
    fn unknown_names_become_custom_buses() {
        let bus = AudioBusId::from("reverb-send");
        assert_eq!(bus, AudioBusId::custom("reverb-send"));
        assert!(!bus.is_builtin());
        assert_eq!(bus.to_string(), "reverb-send");
    }
}
