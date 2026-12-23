//! Serializable audio authoring types for procedural scene documents.
//!
//! The types in this module are plain serde data with fixed-size arrays and
//! enums, so `ignit_procgeo` stays independent of the audio backend crate.
//! Consumers map [`SceneAudioSource`] onto an `AudioSource` ECS component and
//! [`SceneAudioZone`] onto `AudioZone` (plus an optional `AudioZoneTrigger`).

/// Distance attenuation curve for a spatial scene audio source.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum SceneAudioAttenuation {
    /// Linear fade from full volume at `min_distance` to silence at
    /// `max_distance`.
    #[default]
    Linear,
    /// Fade that stays quiet for longer and drops near the source.
    EaseIn,
    /// Fade that drops quickly after `min_distance`.
    EaseOut,
    /// No distance attenuation; the source keeps its volume everywhere.
    None,
}

/// Resolution of the built-in measured HRTF profile.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum SceneAudioHrtfQuality {
    /// Lowest CPU cost.
    Low,
    /// Balanced cost.
    #[default]
    Medium,
    /// Highest detail.
    High,
}

/// Optional binaural HRTF settings for a spatial scene audio source.
#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct SceneAudioHrtf {
    /// Enables binaural rendering for the source.
    pub enabled: bool,
    /// Optional asset-relative path to a custom `.hrir` sphere.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    /// Resolution of the built-in profile; ignored for custom profiles.
    pub quality: SceneAudioHrtfQuality,
}

/// Mixer bus for a scene audio source or zone trigger.
///
/// The built-in buses match the engine mixer names. [`Custom`](Self::Custom)
/// names a bus created on demand by the audio backend.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum SceneAudioBus {
    /// The master output bus.
    Master,
    /// Long-running music.
    Music,
    /// Gameplay sound effects. The default bus.
    #[default]
    Sfx,
    /// Interface clicks and notifications.
    Ui,
    /// Looping ambience and environmental beds.
    Ambient,
    /// Dialogue and voice-over.
    Voice,
    /// A caller-defined bus created on first use.
    Custom(String),
}

impl SceneAudioBus {
    /// Stable mixer name for this bus.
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

    /// Parses a built-in mixer name, falling back to a [`Custom`](Self::Custom)
    /// bus for any other name.
    pub fn from_name(name: impl Into<String>) -> Self {
        let name = name.into();
        match name.as_str() {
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

/// A positional or non-spatial audio source authored in a scene document.
///
/// Fields mirror the engine playback settings with `#[serde(default)]`, so
/// omitted fields use the documented defaults and older documents keep
/// parsing.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct SceneAudioSource {
    /// Stable editor identity, if assigned.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// Optional display name used by editor outliners.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// Clip asset path relative to the file-manager root, for example
    /// `Audio/room_ambience.wav`.
    pub clip: String,
    /// World-space emitter position.
    pub position: [f32; 3],
    /// Mixer bus for the source.
    pub bus: SceneAudioBus,
    /// Linear volume in `0.0..=1.0`.
    pub volume: f32,
    /// Speed and pitch multiplier; `1.0` is normal playback.
    pub playback_rate: f32,
    /// Whether the clip loops while playing.
    pub looping: bool,
    /// Whether the source is positional.
    pub spatial: bool,
    /// Distance attenuation curve.
    pub attenuation: SceneAudioAttenuation,
    /// Distance at which a spatial source plays at full volume, in metres.
    pub min_distance: f32,
    /// Distance at which a spatial source becomes inaudible, in metres.
    pub max_distance: f32,
    /// Applies a distance-driven lowpass so far sources sound muffled.
    pub lowpass: bool,
    /// Left/right panning strength in `0.0..=1.0`.
    pub spatialization_strength: f32,
    /// Shifts pitch from listener/source radial velocity.
    pub doppler: bool,
    /// Scales radial velocity before computing the Doppler ratio.
    pub doppler_strength: f32,
    /// Speed of sound in metres per second.
    pub speed_of_sound: f32,
    /// Maximum playback-rate multiplier applied by Doppler.
    pub max_doppler_ratio: f32,
    /// Optional binaural HRTF rendering.
    pub hrtf: SceneAudioHrtf,
    /// Applies line-of-sight occlusion when a provider publishes a factor.
    pub occlusion: bool,
    /// Lowpass cutoff when fully occluded, in hertz.
    pub occlusion_lowpass: f32,
    /// Linear volume multiplier when fully occluded.
    pub occlusion_gain: f32,
    /// Starts playback automatically as soon as the clip is decoded.
    pub autoplay: bool,
}

impl Default for SceneAudioSource {
    fn default() -> Self {
        Self {
            id: None,
            label: Some("Audio source".to_string()),
            clip: String::new(),
            position: [0.0; 3],
            bus: SceneAudioBus::Sfx,
            volume: 1.0,
            playback_rate: 1.0,
            looping: false,
            spatial: true,
            attenuation: SceneAudioAttenuation::Linear,
            min_distance: 1.0,
            max_distance: 100.0,
            lowpass: true,
            spatialization_strength: 1.0,
            doppler: false,
            doppler_strength: 1.0,
            speed_of_sound: 343.0,
            max_doppler_ratio: 2.0,
            hrtf: SceneAudioHrtf::default(),
            occlusion: true,
            occlusion_lowpass: 800.0,
            occlusion_gain: 0.35,
            autoplay: true,
        }
    }
}

/// Geometry of a scene audio zone in metres.
///
/// Boxes follow the zone's `rotation`; spheres are rotation-invariant.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum SceneAudioZoneShape {
    /// Sphere around the zone position.
    Sphere {
        /// Radius in metres.
        radius: f32,
    },
    /// Box around the zone position.
    Box {
        /// Half extents along the local X, Y, and Z axes in metres.
        half_extents: [f32; 3],
    },
}

impl Default for SceneAudioZoneShape {
    fn default() -> Self {
        Self::Box {
            half_extents: [5.0, 5.0, 5.0],
        }
    }
}

/// Built-in room acoustics presets for a scene audio zone.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum SceneAudioAcoustics {
    /// No reverb send.
    Outdoor,
    /// A small room with short, damped reverb.
    SmallRoom,
    /// A large hall with long reverb.
    #[default]
    Hall,
    /// A cave with long, dark reverb.
    Cave,
    /// A muffled room; primarily useful with a lowpass.
    Muffled,
}

/// How often a scene audio zone trigger plays.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum SceneAudioTriggerMode {
    /// Play once, ever.
    #[default]
    Once,
    /// Play on every entry, subject to the cooldown.
    EveryEnter,
    /// Loop while the listener is inside, stopping on exit.
    LoopWhileInside,
}

/// Optional entry trigger attached to a scene audio zone.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct SceneAudioTrigger {
    /// Clip asset path relative to the file-manager root.
    pub clip: String,
    /// Mixer bus for the trigger sound.
    pub bus: SceneAudioBus,
    /// Playback mode.
    pub mode: SceneAudioTriggerMode,
    /// Linear volume in `0.0..=1.0`.
    pub volume: f32,
    /// Minimum seconds between `EveryEnter` plays.
    pub cooldown: f32,
}

impl Default for SceneAudioTrigger {
    fn default() -> Self {
        Self {
            clip: String::new(),
            bus: SceneAudioBus::Sfx,
            mode: SceneAudioTriggerMode::Once,
            volume: 1.0,
            cooldown: 0.0,
        }
    }
}

/// A room acoustics zone with an optional entry trigger.
///
/// Fields mirror the engine `AudioZone`/`AudioZoneTrigger` components with
/// `#[serde(default)]`, so omitted fields use the documented defaults.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct SceneAudioZone {
    /// Stable editor identity, if assigned.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// Optional display name used by editor outliners.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// Zone geometry.
    pub shape: SceneAudioZoneShape,
    /// World-space zone centre.
    pub position: [f32; 3],
    /// Zone orientation quaternion as `[w, x, y, z]`.
    pub rotation: [f32; 4],
    /// Higher priority wins when zones overlap.
    pub priority: i32,
    /// Reverb character applied to emitters inside the zone.
    pub acoustics: SceneAudioAcoustics,
    /// How strongly sources outside the zone are muffled while the listener is
    /// inside it, in `0.0..=1.0`.
    pub isolation: f32,
    /// When false, sources outside the zone are silenced while the listener is
    /// inside.
    pub audible_outside: bool,
    /// Disabled zones are ignored.
    pub enabled: bool,
    /// Optional entry trigger that plays a clip when the listener enters.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trigger: Option<SceneAudioTrigger>,
}

impl Default for SceneAudioZone {
    fn default() -> Self {
        Self {
            id: None,
            label: Some("Audio zone".to_string()),
            shape: SceneAudioZoneShape::default(),
            position: [0.0; 3],
            rotation: [1.0, 0.0, 0.0, 0.0],
            priority: 0,
            acoustics: SceneAudioAcoustics::Hall,
            isolation: 0.0,
            audible_outside: true,
            enabled: true,
            trigger: None,
        }
    }
}
