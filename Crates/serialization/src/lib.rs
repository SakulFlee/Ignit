//! Document format detection and (de)serialization for engine documents.
//!
//! RON is the canonical format. JSON, TOML, and YAML are supported as
//! alternatives, selected by the file extension:
//!
//! | Extension | Format |
//! |-----------|--------|
//! | `.ron` | RON |
//! | `.json` | JSON |
//! | `.toml` | TOML |
//! | `.yaml`, `.yml` | YAML |
//!
//! Extensions are matched case-insensitively. Paths without a recognised
//! extension fall back to RON so existing asset and storage paths keep working.
//!
//! Use [`DocumentFormat::from_path`] to choose a format, then
//! [`DocumentFormat::serialize`] and [`DocumentFormat::parse`] to round-trip
//! `serde` values such as UI documents, themes, and editor projects.
//!
//! ```
//! use ignit_serialization::DocumentFormat;
//! use serde::{Deserialize, Serialize};
//!
//! #[derive(Debug, PartialEq, Serialize, Deserialize)]
//! struct Config {
//!     name: String,
//! }
//!
//! let config = Config {
//!     name: "demo".into(),
//! };
//! for format in DocumentFormat::ALL {
//!     let source = format.serialize(&config).unwrap();
//!     let parsed: Config = format.parse(&source).unwrap();
//!     assert_eq!(parsed, config);
//! }
//! assert_eq!(DocumentFormat::from_path("scene.ron"), DocumentFormat::Ron);
//! ```

use std::path::Path;

use serde::{Serialize, de::DeserializeOwned};

/// One serialization format for engine documents.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DocumentFormat {
    /// RON (Rusty Object Notation), the canonical engine document format.
    Ron,
    /// JSON.
    Json,
    /// TOML.
    Toml,
    /// YAML.
    Yaml,
}

impl DocumentFormat {
    /// Every supported format, in documentation order.
    pub const ALL: [Self; 4] = [Self::Ron, Self::Json, Self::Toml, Self::Yaml];

    /// Detects a format from a path's extension, falling back to RON.
    pub fn from_path(path: impl AsRef<Path>) -> Self {
        path.as_ref()
            .extension()
            .and_then(|extension| extension.to_str())
            .and_then(Self::from_extension)
            .unwrap_or(Self::Ron)
    }

    /// Detects a format from a bare extension such as `"yaml"` or `".json"`.
    pub fn from_extension(extension: &str) -> Option<Self> {
        let extension = extension.strip_prefix('.').unwrap_or(extension);
        match extension.to_ascii_lowercase().as_str() {
            "ron" => Some(Self::Ron),
            "json" => Some(Self::Json),
            "toml" => Some(Self::Toml),
            "yaml" | "yml" => Some(Self::Yaml),
            _ => None,
        }
    }

    /// Canonical file extension without the leading dot.
    pub fn extension(self) -> &'static str {
        match self {
            Self::Ron => "ron",
            Self::Json => "json",
            Self::Toml => "toml",
            Self::Yaml => "yaml",
        }
    }

    /// Human-readable format name used in errors.
    pub fn name(self) -> &'static str {
        match self {
            Self::Ron => "RON",
            Self::Json => "JSON",
            Self::Toml => "TOML",
            Self::Yaml => "YAML",
        }
    }

    /// Parses a document in this format.
    pub fn parse<T: DeserializeOwned>(self, source: &str) -> Result<T, String> {
        match self {
            Self::Ron => {
                ron::from_str(source).map_err(|error| format!("failed to parse RON: {error}"))
            }
            Self::Json => serde_json::from_str(source)
                .map_err(|error| format!("failed to parse JSON: {error}")),
            Self::Toml => {
                toml::from_str(source).map_err(|error| format!("failed to parse TOML: {error}"))
            }
            Self::Yaml => serde_saphyr::from_str(source)
                .map_err(|error| format!("failed to parse YAML: {error}")),
        }
    }

    /// Serializes a document in this format using canonical formatting.
    pub fn serialize<T: Serialize>(self, value: &T) -> Result<String, String> {
        match self {
            Self::Ron => ron::ser::to_string_pretty(value, ron::ser::PrettyConfig::default())
                .map_err(|error| format!("failed to serialize RON: {error}")),
            Self::Json => serde_json::to_string_pretty(value)
                .map_err(|error| format!("failed to serialize JSON: {error}")),
            Self::Toml => toml::to_string_pretty(value)
                .map_err(|error| format!("failed to serialize TOML: {error}")),
            Self::Yaml => serde_saphyr::to_string(value)
                .map_err(|error| format!("failed to serialize YAML: {error}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::{Deserialize, Serialize};

    #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
    struct Sample {
        name: String,
        optional: Option<u32>,
        children: Vec<Sample>,
        kind: Kind,
        #[serde(default)]
        label: Option<String>,
    }

    #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
    enum Kind {
        Unit,
        Newtype(u32),
        Struct { value: f32 },
        Tuple(u8, u8),
    }

    fn sample() -> Sample {
        Sample {
            name: "root".into(),
            optional: None,
            kind: Kind::Struct { value: 0.5 },
            label: None,
            children: vec![
                Sample {
                    name: "on".into(),
                    optional: Some(7),
                    kind: Kind::Unit,
                    label: Some("null".into()),
                    children: Vec::new(),
                },
                Sample {
                    name: "multi\nline".into(),
                    optional: None,
                    kind: Kind::Tuple(1, 2),
                    label: None,
                    children: vec![Sample {
                        name: "grandchild".into(),
                        optional: None,
                        kind: Kind::Newtype(9),
                        label: Some("!tag".into()),
                        children: Vec::new(),
                    }],
                },
            ],
        }
    }

    #[test]
    fn detects_extensions_case_insensitively() {
        assert_eq!(DocumentFormat::from_path("hud.ui.ron"), DocumentFormat::Ron);
        assert_eq!(
            DocumentFormat::from_path("hud.ui.JSON"),
            DocumentFormat::Json
        );
        assert_eq!(
            DocumentFormat::from_path("hud.ui.toml"),
            DocumentFormat::Toml
        );
        assert_eq!(
            DocumentFormat::from_path("hud.ui.yaml"),
            DocumentFormat::Yaml
        );
        assert_eq!(
            DocumentFormat::from_path("hud.ui.YML"),
            DocumentFormat::Yaml
        );
        assert_eq!(DocumentFormat::from_path("hud.ui"), DocumentFormat::Ron);
        assert_eq!(DocumentFormat::from_path("hud"), DocumentFormat::Ron);
        assert_eq!(DocumentFormat::from_path("hud.txt"), DocumentFormat::Ron);
    }

    #[test]
    fn parses_leading_dot_extensions() {
        assert_eq!(
            DocumentFormat::from_extension(".json"),
            Some(DocumentFormat::Json)
        );
        assert_eq!(
            DocumentFormat::from_extension("YAML"),
            Some(DocumentFormat::Yaml)
        );
        assert_eq!(DocumentFormat::from_extension("txt"), None);
    }

    #[test]
    fn round_trips_every_format() {
        let sample = sample();
        for format in DocumentFormat::ALL {
            let source = format
                .serialize(&sample)
                .unwrap_or_else(|error| panic!("{}: {error}", format.name()));
            let parsed: Sample = format
                .parse(&source)
                .unwrap_or_else(|error| panic!("{}: {error}\n{source}", format.name()));
            assert_eq!(parsed, sample, "{}", format.name());
        }
    }

    #[test]
    fn errors_name_the_format() {
        let error = DocumentFormat::Json
            .parse::<Sample>("not json")
            .unwrap_err();
        assert!(error.contains("JSON"), "{error}");
        let error = DocumentFormat::Yaml
            .parse::<Sample>("not: [valid")
            .unwrap_err();
        assert!(error.contains("YAML"), "{error}");
    }
}
