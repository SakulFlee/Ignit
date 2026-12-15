//! Audio debug overlay.
//!
//! Draws the listener axes, emitter spheres, attenuation rings, zone
//! boundaries, and a listener-to-emitter line through
//! [`AudioDebugLineSegments`]. The overlay is off by default; `Alt+F6`
//! toggles it, and `Alt+F7`–`Alt+F10` toggle its categories.

use cgmath::{InnerSpace, Point3, Quaternion, Vector3};
use ignit_app::Module;
use ignit_debug_render::AudioDebugLineSegments;
use ignit_ecs::{Commands, ComponentAccess, System, World};
use ignit_ecs_bridge::{ActiveCamera, InputModifiers, InputSnapshot, Position, Rotation};
use wgpu::{Device, Queue};
use winit::keyboard::{KeyCode, ModifiersState, PhysicalKey};

use crate::{
    AudioDebugSettings, AudioListener, AudioSource, AudioZone, AudioZoneAcoustics, AudioZoneShape,
};

const MAX_EMITTERS: usize = 64;
const MAX_ZONES: usize = 64;
const RING_SEGMENTS: usize = 24;

/// Edge-detected toggle for [`AudioDebugSettings::enabled`].
#[derive(Debug, Clone, Copy)]
pub struct AudioDebugToggle {
    pub key: KeyCode,
    pub modifiers: ModifiersState,
    was_pressed: bool,
}

impl AudioDebugToggle {
    /// Creates a toggle for `key` without a modifier requirement.
    pub fn new(key: KeyCode) -> Self {
        Self {
            key,
            modifiers: ModifiersState::empty(),
            was_pressed: false,
        }
    }

    /// Creates a toggle that requires Shift to be held.
    pub fn with_shift(key: KeyCode) -> Self {
        Self::with_modifiers(key, ModifiersState::SHIFT)
    }

    /// Creates a toggle that requires `modifiers` to be held.
    pub fn with_modifiers(key: KeyCode, modifiers: ModifiersState) -> Self {
        Self {
            key,
            modifiers,
            was_pressed: false,
        }
    }

    /// Updates the edge state and toggles `settings` on a fresh press.
    pub fn update(&mut self, pressed: bool, settings: &mut AudioDebugSettings) -> bool {
        let toggled = pressed && !self.was_pressed;
        if toggled {
            settings.enabled = !settings.enabled;
        }
        self.was_pressed = pressed;
        toggled
    }
}

/// Draws the audio listener and emitters through the debug renderer.
#[derive(Debug, Clone)]
pub struct AudioDebug {
    toggle_key: KeyCode,
    toggle_modifiers: ModifiersState,
}

impl Default for AudioDebug {
    fn default() -> Self {
        Self::new()
    }
}

impl AudioDebug {
    /// Creates the module with `Alt+F6` as the master toggle and drawing disabled.
    pub fn new() -> Self {
        Self {
            toggle_key: KeyCode::F6,
            toggle_modifiers: ModifiersState::ALT,
        }
    }

    /// Replaces the master toggle key and removes its modifier requirement.
    pub fn with_toggle_key(mut self, key: KeyCode) -> Self {
        self.toggle_key = key;
        self.toggle_modifiers = ModifiersState::empty();
        self
    }

    /// Replaces the master toggle key and requires Shift to be held.
    pub fn with_shift_toggle_key(mut self, key: KeyCode) -> Self {
        self.toggle_key = key;
        self.toggle_modifiers = ModifiersState::SHIFT;
        self
    }

    /// Replaces the master toggle key and requires `modifiers` to be held.
    pub fn with_toggle_modifiers(mut self, key: KeyCode, modifiers: ModifiersState) -> Self {
        self.toggle_key = key;
        self.toggle_modifiers = modifiers;
        self
    }
}

impl Module for AudioDebug {
    fn setup(&self, ecs: &mut World, _device: &Device, _queue: &Queue) -> Vec<Box<dyn System>> {
        if ecs.get_resource::<AudioDebugSettings>().is_none() {
            ecs.insert_resource(AudioDebugSettings::default());
        }
        if ecs.get_resource::<AudioDebugToggle>().is_none() {
            ecs.insert_resource(AudioDebugToggle::with_modifiers(
                self.toggle_key,
                self.toggle_modifiers,
            ));
        }
        if ecs.get_resource::<AudioDebugLineSegments>().is_none() {
            ecs.insert_resource(AudioDebugLineSegments::default());
        }

        vec![Box::new(AudioDebugSystem::new())]
    }
}

const SHORTCUT_KEYS: [KeyCode; 4] = [KeyCode::F7, KeyCode::F8, KeyCode::F9, KeyCode::F10];

fn apply_category_shortcut(settings: &mut AudioDebugSettings, index: usize) {
    match index {
        0 => settings.listener = !settings.listener,
        1 => settings.emitters = !settings.emitters,
        2 => settings.distances = !settings.distances,
        3 => settings.zones = !settings.zones,
        _ => {}
    }
}

struct AudioDebugSystem {
    access: ComponentAccess,
    shortcut_was_pressed: [bool; 4],
}

impl AudioDebugSystem {
    fn new() -> Self {
        Self {
            access: ComponentAccess::new()
                .reads::<InputModifiers>()
                .reads::<InputSnapshot>()
                .reads::<Position>()
                .reads::<Rotation>()
                .reads::<AudioSource>()
                .reads::<AudioListener>()
                .reads::<AudioZone>()
                .reads::<ActiveCamera>()
                .writes::<AudioDebugSettings>()
                .writes::<AudioDebugToggle>()
                .writes::<AudioDebugLineSegments>(),
            shortcut_was_pressed: [false; 4],
        }
    }
}

impl System for AudioDebugSystem {
    fn name(&self) -> &str {
        "sys_audio_debug"
    }

    fn access(&self) -> &ComponentAccess {
        &self.access
    }

    fn run(&mut self, world: &World, _commands: &mut Commands) {
        let Some(mut settings) = world.get_resource_mut::<AudioDebugSettings>() else {
            return;
        };

        let modifiers = world
            .get_resource::<InputModifiers>()
            .map(|modifiers| *modifiers)
            .unwrap_or_default();
        let key_down = |key: KeyCode| {
            world.get_resource::<InputSnapshot>().is_some_and(|input| {
                input
                    .0
                    .button_state_any(&ignit_app::input::InputButton::Keyboard(PhysicalKey::Code(
                        key,
                    )))
                    .map(|(_, pressed)| pressed)
                    .unwrap_or(false)
            })
        };
        let (toggle_key, toggle_modifiers) = world
            .get_resource::<AudioDebugToggle>()
            .map_or((None, ModifiersState::empty()), |toggle| {
                (Some(toggle.key), toggle.modifiers)
            });
        let pressed = toggle_key
            .is_some_and(|key| key_down(key) && modifiers.matches_exactly(toggle_modifiers));
        if let Some(mut toggle) = world.get_resource_mut::<AudioDebugToggle>()
            && toggle.update(pressed, &mut settings)
        {
            log::debug!("Audio debug overlay enabled: {}", settings.enabled);
        }
        let alt = modifiers.matches_exactly(ModifiersState::ALT);
        for (index, key) in SHORTCUT_KEYS.into_iter().enumerate() {
            let pressed = alt && key_down(key);
            if pressed && !self.shortcut_was_pressed[index] {
                apply_category_shortcut(&mut settings, index);
            }
            self.shortcut_was_pressed[index] = pressed;
        }

        let Some(mut lines) = world.get_resource_mut::<AudioDebugLineSegments>() else {
            return;
        };
        lines.0.clear();
        if !settings.enabled {
            return;
        }

        let listener = listener_pose(world);
        if settings.listener
            && let Some((position, orientation)) = listener
        {
            append_axes(&mut lines.0, position, orientation, settings.axis_length);
        }

        if settings.zones {
            append_zones(world, &mut lines.0);
        }

        let Some(sources) = world.get_component_store::<AudioSource>() else {
            return;
        };
        let positions = world.get_component_store::<Position>();
        let mut drawn = 0;
        for entity in world.entities() {
            if drawn >= MAX_EMITTERS {
                break;
            }
            let Some(source) = sources.get_component(entity.index) else {
                continue;
            };
            let Some(position) = positions
                .as_ref()
                .and_then(|store| store.get_component(entity.index))
                .map(|position| position.0)
            else {
                continue;
            };
            drawn += 1;

            if settings.emitters {
                append_emitter(&mut lines.0, position, settings.emitter_radius);
            }
            if let Some((listener_position, _)) = listener {
                let direction = position - listener_position;
                let distance = direction.magnitude();
                if settings.emitters {
                    push_line(
                        &mut lines.0,
                        listener_position,
                        position,
                        distance_color(distance, source.settings.max_distance),
                    );
                }
                if settings.distances && source.settings.spatial {
                    let min_color = [0.35, 0.95, 0.55];
                    let max_color = [0.95, 0.55, 0.2];
                    push_circle(
                        &mut lines.0,
                        position,
                        source.settings.min_distance.max(0.01),
                        0,
                        min_color,
                    );
                    push_circle(
                        &mut lines.0,
                        position,
                        source.settings.max_distance.max(0.02),
                        0,
                        max_color,
                    );
                }
            }
        }
    }
}

fn append_zones(world: &World, lines: &mut Vec<[f32; 6]>) {
    let Some(zones) = world.get_component_store::<AudioZone>() else {
        return;
    };
    let positions = world.get_component_store::<Position>();
    let rotations = world.get_component_store::<Rotation>();
    let mut drawn = 0;
    for entity in world.entities() {
        if drawn >= MAX_ZONES {
            break;
        }
        let Some(zone) = zones.get_component(entity.index) else {
            continue;
        };
        if !zone.enabled {
            continue;
        }
        let Some(center) = positions
            .as_ref()
            .and_then(|store| store.get_component(entity.index))
            .map(|position| position.0)
        else {
            continue;
        };
        let rotation = rotations
            .as_ref()
            .and_then(|store| store.get_component(entity.index))
            .map_or(Quaternion::new(1.0, 0.0, 0.0, 0.0), |rotation| rotation.0);
        append_zone(
            lines,
            center,
            rotation,
            zone.shape,
            zone_color(zone.acoustics),
        );
        drawn += 1;
    }
}

fn append_zone(
    lines: &mut Vec<[f32; 6]>,
    center: Point3<f32>,
    rotation: Quaternion<f32>,
    shape: AudioZoneShape,
    color: [f32; 3],
) {
    match shape {
        AudioZoneShape::Sphere { radius } => {
            for plane in 0..3 {
                push_circle(lines, center, radius.max(0.01), plane, color);
            }
        }
        AudioZoneShape::Box { half_extents } => {
            let half = Vector3::new(
                half_extents.x.max(0.0),
                half_extents.y.max(0.0),
                half_extents.z.max(0.0),
            );
            let mut corners = [Point3::new(0.0, 0.0, 0.0); 8];
            for (index, corner) in corners.iter_mut().enumerate() {
                let sx = if index & 1 == 0 { -1.0 } else { 1.0 };
                let sy = if index & 2 == 0 { -1.0 } else { 1.0 };
                let sz = if index & 4 == 0 { -1.0 } else { 1.0 };
                *corner = center + rotation * Vector3::new(sx * half.x, sy * half.y, sz * half.z);
            }
            for (a, b) in [
                (0, 1),
                (2, 3),
                (4, 5),
                (6, 7),
                (0, 2),
                (1, 3),
                (4, 6),
                (5, 7),
                (0, 4),
                (1, 5),
                (2, 6),
                (3, 7),
            ] {
                push_line(lines, corners[a], corners[b], color);
            }
        }
    }
}

fn zone_color(acoustics: AudioZoneAcoustics) -> [f32; 3] {
    match acoustics {
        AudioZoneAcoustics::Outdoor => [0.4, 0.85, 0.45],
        AudioZoneAcoustics::SmallRoom => [0.95, 0.82, 0.3],
        AudioZoneAcoustics::Hall => [0.35, 0.62, 1.0],
        AudioZoneAcoustics::Cave => [0.72, 0.4, 0.95],
        AudioZoneAcoustics::Muffled => [0.65, 0.65, 0.65],
    }
}

fn listener_pose(world: &World) -> Option<(Point3<f32>, Quaternion<f32>)> {
    let explicit = world
        .get_component_store::<AudioListener>()
        .and_then(|store| {
            world.entities().find(|entity| {
                store
                    .get_component(entity.index)
                    .is_some_and(|listener| listener.enabled)
            })
        });
    let entity =
        explicit.or_else(|| world.get_resource::<ActiveCamera>().map(|camera| camera.0))?;
    let position = world
        .get_component_store::<Position>()
        .and_then(|store| store.get_component(entity.index).copied())
        .map_or(Point3::new(0.0, 0.0, 0.0), |position| position.0);
    let rotation = world
        .get_component_store::<Rotation>()
        .and_then(|store| store.get_component(entity.index).copied())
        .map_or(Quaternion::new(1.0, 0.0, 0.0, 0.0), |rotation| rotation.0);
    Some((position, rotation))
}

fn append_axes(
    lines: &mut Vec<[f32; 6]>,
    position: Point3<f32>,
    orientation: Quaternion<f32>,
    length: f32,
) {
    let origin = position;
    for (axis, color) in [
        (Vector3::unit_x(), [0.95, 0.25, 0.25]),
        (Vector3::unit_y(), [0.35, 0.95, 0.35]),
        (Vector3::unit_z(), [0.3, 0.5, 1.0]),
    ] {
        let direction = orientation * axis;
        push_line(lines, origin, origin + direction * length, color);
    }
}

fn append_emitter(lines: &mut Vec<[f32; 6]>, position: Point3<f32>, radius: f32) {
    for plane in 0..3 {
        push_circle(lines, position, radius, plane, [0.2, 0.8, 1.0]);
    }
}

fn distance_color(distance: f32, max_distance: f32) -> [f32; 3] {
    let t = (distance / max_distance.max(0.01)).clamp(0.0, 1.0);
    [t, 1.0 - t, 0.25]
}

fn push_circle(
    lines: &mut Vec<[f32; 6]>,
    center: Point3<f32>,
    radius: f32,
    plane: u8,
    color: [f32; 3],
) {
    let step = std::f32::consts::TAU / RING_SEGMENTS as f32;
    for index in 0..RING_SEGMENTS {
        let a = index as f32 * step;
        let b = (index + 1) as f32 * step;
        let point = |angle: f32| {
            let (sin, cos) = angle.sin_cos();
            match plane {
                0 => Point3::new(center.x + cos * radius, center.y, center.z + sin * radius),
                1 => Point3::new(center.x + cos * radius, center.y + sin * radius, center.z),
                _ => Point3::new(center.x, center.y + cos * radius, center.z + sin * radius),
            }
        };
        push_line(lines, point(a), point(b), color);
    }
}

fn push_line(lines: &mut Vec<[f32; 6]>, a: Point3<f32>, b: Point3<f32>, color: [f32; 3]) {
    lines.push([a.x, a.y, a.z, color[0], color[1], color[2]]);
    lines.push([b.x, b.y, b.z, color[0], color[1], color[2]]);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_start_disabled() {
        assert!(!AudioDebugSettings::default().enabled);
    }

    #[test]
    fn lines_carry_the_requested_colour() {
        let mut lines = Vec::new();
        push_line(
            &mut lines,
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(1.0, 0.0, 0.0),
            [1.0, 0.0, 0.0],
        );
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0], [0.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
        assert_eq!(lines[1], [1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
    }

    #[test]
    fn circles_use_two_vertices_per_segment() {
        let mut lines = Vec::new();
        push_circle(
            &mut lines,
            Point3::new(0.0, 0.0, 0.0),
            2.0,
            0,
            [0.5, 0.5, 0.5],
        );
        assert_eq!(lines.len(), RING_SEGMENTS * 2);
    }

    #[test]
    fn zones_draw_spheres_and_boxes() {
        let mut sphere = Vec::new();
        append_zone(
            &mut sphere,
            Point3::new(0.0, 0.0, 0.0),
            Quaternion::new(1.0, 0.0, 0.0, 0.0),
            AudioZoneShape::Sphere { radius: 2.0 },
            [1.0, 0.0, 0.0],
        );
        assert_eq!(sphere.len(), 3 * RING_SEGMENTS * 2);

        let mut box_lines = Vec::new();
        append_zone(
            &mut box_lines,
            Point3::new(0.0, 0.0, 0.0),
            Quaternion::new(1.0, 0.0, 0.0, 0.0),
            AudioZoneShape::Box {
                half_extents: Vector3::new(1.0, 2.0, 3.0),
            },
            [0.0, 1.0, 0.0],
        );
        assert_eq!(box_lines.len(), 12 * 2);

        use cgmath::{Rad, Rotation3};
        let rotation =
            Quaternion::from_axis_angle(Vector3::unit_y(), Rad(std::f32::consts::FRAC_PI_2));
        let mut rotated = Vec::new();
        append_zone(
            &mut rotated,
            Point3::new(5.0, 0.0, 0.0),
            rotation,
            AudioZoneShape::Box {
                half_extents: Vector3::new(1.0, 2.0, 3.0),
            },
            [0.0, 0.0, 1.0],
        );
        let expected = Point3::new(5.0, 0.0, 0.0) + rotation * Vector3::new(-1.0, -2.0, -3.0);
        assert_eq!(rotated[0][0..3], [expected.x, expected.y, expected.z]);
    }

    #[test]
    fn enabled_overlay_publishes_zone_wireframes() {
        let mut world = World::new();
        world.insert_resource(AudioDebugSettings {
            enabled: true,
            listener: false,
            emitters: false,
            distances: false,
            zones: true,
            ..Default::default()
        });
        world.insert_resource(AudioDebugToggle::with_shift(KeyCode::F10));
        world.insert_resource(AudioDebugLineSegments::default());
        world.spawn_bundle((
            AudioZone::new(AudioZoneShape::Box {
                half_extents: Vector3::new(1.0, 2.0, 3.0),
            }),
            Position(Point3::new(2.0, 3.0, 4.0)),
        ));

        let mut system = AudioDebugSystem::new();
        system.run(&world, &mut Commands::new());

        let lines = world
            .get_resource::<AudioDebugLineSegments>()
            .expect("audio debug lines");
        assert_eq!(lines.0.len(), 12 * 2);
    }

    #[test]
    fn emitters_past_the_first_entity_batch_are_drawn() {
        let mut world = World::new();
        for _ in 0..(MAX_EMITTERS + 12) {
            world.spawn_bundle(());
        }
        let camera = world.spawn_bundle((
            Position(Point3::new(0.0, 0.0, 0.0)),
            Rotation(quaternion_identity()),
        ));
        world.insert_resource(ActiveCamera(camera));
        world.spawn_bundle((
            AudioSource::new("Audio/test.wav"),
            Position(Point3::new(2.0, 0.0, 0.0)),
        ));
        world.insert_resource(AudioDebugSettings {
            enabled: true,
            listener: false,
            emitters: true,
            distances: true,
            zones: false,
            ..Default::default()
        });
        world.insert_resource(AudioDebugToggle::with_shift(KeyCode::F10));
        world.insert_resource(AudioDebugLineSegments::default());

        let mut system = AudioDebugSystem::new();
        system.run(&world, &mut Commands::new());

        let lines = world
            .get_resource::<AudioDebugLineSegments>()
            .expect("audio debug lines");
        // Three emitter circles, the listener line, and min/max distance rings.
        assert_eq!(
            lines.0.len(),
            3 * RING_SEGMENTS * 2 + 2 + 2 * RING_SEGMENTS * 2
        );
    }

    fn quaternion_identity() -> Quaternion<f32> {
        Quaternion::new(1.0, 0.0, 0.0, 0.0)
    }

    #[test]
    fn toggle_is_edge_detected() {
        let mut toggle = AudioDebugToggle::with_shift(KeyCode::F10);
        let mut settings = AudioDebugSettings::default();
        assert!(toggle.update(true, &mut settings));
        assert!(settings.enabled);
        assert!(!toggle.update(true, &mut settings));
        assert!(settings.enabled);
        assert!(!toggle.update(false, &mut settings));
        assert!(toggle.update(true, &mut settings));
        assert!(!settings.enabled);
    }

    #[test]
    fn alt_category_shortcuts_flip_each_category() {
        let mut settings = AudioDebugSettings::default();
        for index in 0..4 {
            let before = (
                settings.listener,
                settings.emitters,
                settings.distances,
                settings.zones,
            );
            apply_category_shortcut(&mut settings, index);
            let after = (
                settings.listener,
                settings.emitters,
                settings.distances,
                settings.zones,
            );
            let changed = match index {
                0 => after.0 != before.0 && after.1 == before.1,
                1 => after.1 != before.1 && after.0 == before.0,
                2 => after.2 != before.2 && after.0 == before.0,
                3 => after.3 != before.3 && after.0 == before.0,
                _ => false,
            };
            assert!(changed, "category {index} did not toggle independently");
        }
    }
}
