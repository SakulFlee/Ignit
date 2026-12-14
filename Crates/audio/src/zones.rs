use std::collections::{HashMap, HashSet};

use cgmath::{InnerSpace, Point3, Quaternion, Vector3};
use ignit_ecs::Entity;

use crate::{AudioBusId, AudioClipHandle};

/// A region with room acoustics and optional playback triggers.
#[derive(Clone, Debug)]
pub struct AudioZone {
    /// Region around the zone entity's `Position`.
    pub shape: AudioZoneShape,
    /// Higher priority wins when zones overlap.
    pub priority: i32,
    /// Reverb character applied to emitters inside the zone.
    pub acoustics: AudioZoneAcoustics,
    /// How strongly sources outside this zone are muffled while the listener is
    /// inside it (`0.0..=1.0`).
    pub isolation: f32,
    /// When false, sources outside the zone are silenced entirely while the
    /// listener is inside.
    pub audible_outside: bool,
    /// Disabled zones are ignored.
    pub enabled: bool,
}

impl AudioZone {
    /// Creates an enabled zone with the given shape and no isolation.
    pub fn new(shape: AudioZoneShape) -> Self {
        Self {
            shape,
            priority: 0,
            acoustics: AudioZoneAcoustics::Hall,
            isolation: 0.0,
            audible_outside: true,
            enabled: true,
        }
    }

    /// Returns whether `point` is inside the zone when centred at `center`
    /// with identity rotation.
    pub fn contains(&self, center: Point3<f32>, point: Point3<f32>) -> bool {
        self.shape.contains(center, point)
    }

    /// Returns whether `point` is inside the zone when centred at `center`
    /// and oriented by `rotation`.
    ///
    /// Boxes follow the entity's rotation; spheres are rotation-invariant.
    pub fn contains_oriented(
        &self,
        center: Point3<f32>,
        rotation: Quaternion<f32>,
        point: Point3<f32>,
    ) -> bool {
        self.shape.contains_oriented(center, rotation, point)
    }
}

/// Zone geometry.
///
/// Boxes follow the zone entity's `Rotation`; spheres are rotation-invariant.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum AudioZoneShape {
    /// A sphere around the zone centre.
    Sphere {
        /// Radius in metres.
        radius: f32,
    },
    /// An axis-aligned box around the zone centre.
    Box {
        /// Half extents in metres.
        half_extents: Vector3<f32>,
    },
}

impl AudioZoneShape {
    /// Returns whether `point` lies inside the shape at `center` with
    /// identity rotation.
    pub fn contains(&self, center: Point3<f32>, point: Point3<f32>) -> bool {
        self.contains_oriented(center, Quaternion::new(1.0, 0.0, 0.0, 0.0), point)
    }

    /// Returns whether `point` lies inside the shape at `center` and oriented
    /// by `rotation`.
    pub fn contains_oriented(
        &self,
        center: Point3<f32>,
        rotation: Quaternion<f32>,
        point: Point3<f32>,
    ) -> bool {
        match self {
            Self::Sphere { radius } => {
                let delta = point - center;
                delta.dot(delta) <= radius.max(0.0).powi(2)
            }
            Self::Box { half_extents } => {
                let local = rotation.conjugate() * (point - center);
                local.x.abs() <= half_extents.x.max(0.0)
                    && local.y.abs() <= half_extents.y.max(0.0)
                    && local.z.abs() <= half_extents.z.max(0.0)
            }
        }
    }
}

/// Built-in room acoustics presets.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AudioZoneAcoustics {
    /// No reverb send.
    Outdoor,
    /// A small room with short, damped reverb.
    SmallRoom,
    /// A large hall with long reverb.
    Hall,
    /// A cave with long, dark reverb.
    Cave,
    /// A muffled room; primarily useful with a lowpass.
    Muffled,
}

impl AudioZoneAcoustics {
    /// Every preset, in mixer creation order.
    pub const ALL: [Self; 5] = [
        Self::Outdoor,
        Self::SmallRoom,
        Self::Hall,
        Self::Cave,
        Self::Muffled,
    ];

    /// Reverb feedback for this preset.
    pub const fn feedback(self) -> f64 {
        match self {
            Self::Outdoor => 0.0,
            Self::SmallRoom => 0.75,
            Self::Hall => 0.9,
            Self::Cave => 0.95,
            Self::Muffled => 0.85,
        }
    }

    /// Reverb damping for this preset.
    pub const fn damping(self) -> f64 {
        match self {
            Self::Outdoor => 0.0,
            Self::SmallRoom => 0.4,
            Self::Hall => 0.2,
            Self::Cave => 0.55,
            Self::Muffled => 0.8,
        }
    }

    /// Linear send level applied when an emitter is in this preset's zone.
    pub const fn wet_volume(self) -> f32 {
        match self {
            Self::Outdoor => 0.0,
            Self::SmallRoom => 0.2,
            Self::Hall => 0.35,
            Self::Cave => 0.45,
            Self::Muffled => 0.25,
        }
    }
}

/// How often an [`AudioZoneTrigger`] plays.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AudioZoneTriggerMode {
    /// Play once, ever.
    #[default]
    Once,
    /// Play on every entry, subject to the cooldown.
    EveryEnter,
    /// Loop while the listener is inside, stopping on exit.
    LoopWhileInside,
}

/// Plays a clip when the listener enters the zone.
#[derive(Clone, Debug)]
pub struct AudioZoneTrigger {
    /// Clip to play.
    pub clip: AudioClipHandle,
    /// Mixer bus for the trigger sound.
    pub bus: AudioBusId,
    /// Playback mode.
    pub mode: AudioZoneTriggerMode,
    /// Linear volume.
    pub volume: f32,
    /// Minimum seconds between `EveryEnter` plays.
    pub cooldown: f32,
}

impl AudioZoneTrigger {
    /// Creates a `Sfx` trigger that plays once.
    pub fn new(clip: impl Into<AudioClipHandle>) -> Self {
        Self {
            clip: clip.into(),
            bus: AudioBusId::Sfx,
            mode: AudioZoneTriggerMode::Once,
            volume: 1.0,
            cooldown: 0.0,
        }
    }
}

/// Published when the listener enters or leaves an [`AudioZone`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AudioZoneEvent {
    /// Zone entity.
    pub zone: Entity,
    /// Enter or exit.
    pub kind: AudioZoneEventKind,
}

/// Direction of an [`AudioZoneEvent`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AudioZoneEventKind {
    /// The listener entered the zone.
    Entered,
    /// The listener left the zone.
    Exited,
}

/// Listener zone state, refreshed every frame by the audio system.
#[derive(Clone, Debug, Default)]
pub struct AudioZoneState {
    /// Every enabled zone containing the listener, highest priority first.
    pub listener_zones: Vec<Entity>,
    /// The primary listener zone (highest priority, then smallest volume).
    pub listener_zone: Option<Entity>,
    /// Internal trigger bookkeeping.
    pub(crate) playing_triggers: HashSet<Entity>,
    /// Zones whose `Once` trigger has already fired.
    pub(crate) played_once: HashSet<Entity>,
    /// Last trigger time for cooldowns, in seconds.
    pub(crate) last_trigger: HashMap<Entity, f64>,
}

impl AudioZoneState {
    /// Returns whether the listener is inside `zone`.
    pub fn contains(&self, zone: Entity) -> bool {
        self.listener_zones.contains(&zone)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sphere_containment_includes_the_boundary() {
        let shape = AudioZoneShape::Sphere { radius: 2.0 };
        let center = Point3::new(0.0, 0.0, 0.0);
        assert!(shape.contains(center, Point3::new(2.0, 0.0, 0.0)));
        assert!(!shape.contains(center, Point3::new(2.1, 0.0, 0.0)));
    }

    #[test]
    fn rotated_box_containment_follows_entity_rotation() {
        use cgmath::{Rad, Rotation3};

        let shape = AudioZoneShape::Box {
            half_extents: Vector3::new(4.0, 1.0, 1.0),
        };
        let center = Point3::new(0.0, 0.0, 0.0);
        let rotation =
            Quaternion::from_axis_angle(Vector3::unit_y(), Rad(std::f32::consts::FRAC_PI_2));
        let world = center + rotation * Vector3::new(3.0, 0.0, 0.0);

        assert!(shape.contains_oriented(center, rotation, world));
        assert!(!shape.contains_oriented(center, rotation, Point3::new(3.0, 0.0, 0.0)));
        assert!(!shape.contains(center, world));
    }

    #[test]
    fn box_containment_is_axis_aligned() {
        let shape = AudioZoneShape::Box {
            half_extents: Vector3::new(1.0, 2.0, 3.0),
        };
        let center = Point3::new(5.0, 5.0, 5.0);
        assert!(shape.contains(center, Point3::new(5.0, 7.0, 8.0)));
        assert!(!shape.contains(center, Point3::new(6.1, 5.0, 5.0)));
    }

    #[test]
    fn outdoor_has_no_wet_send() {
        assert_eq!(AudioZoneAcoustics::Outdoor.wet_volume(), 0.0);
        assert!(AudioZoneAcoustics::Hall.wet_volume() > 0.0);
    }
}
