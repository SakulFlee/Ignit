//! Audio debug overlay.
//!
//! Draws the listener axes, emitter spheres, attenuation rings, and a
//! listener-to-emitter line through [`AudioDebugLineSegments`]. The overlay is
//! off by default; `F11` toggles it.

use cgmath::{InnerSpace, Point3, Quaternion, Vector3};
use ignit_app::Module;
use ignit_debug_render::AudioDebugLineSegments;
use ignit_ecs::{Commands, ComponentAccess, System, World};
use ignit_ecs_bridge::{ActiveCamera, InputSnapshot, Position, Rotation};
use wgpu::{Device, Queue};
use winit::keyboard::{KeyCode, PhysicalKey};

use crate::{AudioListener, AudioSource};

const MAX_EMITTERS: usize = 64;
const RING_SEGMENTS: usize = 24;

/// Which audio debug categories to draw.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AudioDebugSettings {
    /// Master switch, toggled with the module's key.
    pub enabled: bool,
    /// Draw the listener position and forward/up axes.
    pub listener: bool,
    /// Draw emitter spheres and their listener lines.
    pub emitters: bool,
    /// Draw the min/max distance rings around spatial emitters.
    pub distances: bool,
    /// Axis length in metres.
    pub axis_length: f32,
    /// Emitter sphere radius in metres.
    pub emitter_radius: f32,
}

impl Default for AudioDebugSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            listener: true,
            emitters: true,
            distances: true,
            axis_length: 0.6,
            emitter_radius: 0.25,
        }
    }
}

/// Edge-detected toggle for [`AudioDebugSettings::enabled`].
#[derive(Debug, Clone, Copy)]
pub struct AudioDebugToggle {
    pub key: KeyCode,
    was_pressed: bool,
}

impl AudioDebugToggle {
    /// Creates a toggle for `key`.
    pub fn new(key: KeyCode) -> Self {
        Self {
            key,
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
}

impl Default for AudioDebug {
    fn default() -> Self {
        Self::new()
    }
}

impl AudioDebug {
    /// Creates the module with `F11` as the toggle key and drawing disabled.
    pub fn new() -> Self {
        Self {
            toggle_key: KeyCode::F11,
        }
    }

    /// Replaces the toggle key.
    pub fn with_toggle_key(mut self, key: KeyCode) -> Self {
        self.toggle_key = key;
        self
    }
}

impl Module for AudioDebug {
    fn setup(&self, ecs: &mut World, _device: &Device, _queue: &Queue) -> Vec<Box<dyn System>> {
        if ecs.get_resource::<AudioDebugSettings>().is_none() {
            ecs.insert_resource(AudioDebugSettings::default());
        }
        if ecs.get_resource::<AudioDebugToggle>().is_none() {
            ecs.insert_resource(AudioDebugToggle::new(self.toggle_key));
        }
        if ecs.get_resource::<AudioDebugLineSegments>().is_none() {
            ecs.insert_resource(AudioDebugLineSegments::default());
        }

        vec![Box::new(AudioDebugSystem::new())]
    }
}

struct AudioDebugSystem {
    access: ComponentAccess,
}

impl AudioDebugSystem {
    fn new() -> Self {
        Self {
            access: ComponentAccess::new()
                .reads::<InputSnapshot>()
                .reads::<Position>()
                .reads::<Rotation>()
                .reads::<AudioSource>()
                .reads::<AudioListener>()
                .reads::<ActiveCamera>()
                .writes::<AudioDebugSettings>()
                .writes::<AudioDebugToggle>()
                .writes::<AudioDebugLineSegments>(),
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

        let toggle_key = world
            .get_resource::<AudioDebugToggle>()
            .map(|toggle| toggle.key);
        let pressed = toggle_key.is_some_and(|key| {
            world
                .get_resource::<InputSnapshot>()
                .and_then(|input| {
                    input
                        .0
                        .button_state_any(&ignit_app::input::InputButton::Keyboard(
                            PhysicalKey::Code(key),
                        ))
                        .map(|(_, pressed)| pressed)
                })
                .unwrap_or(false)
        });
        if let Some(mut toggle) = world.get_resource_mut::<AudioDebugToggle>() {
            toggle.update(pressed, &mut settings);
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

        let Some(sources) = world.get_component_store::<AudioSource>() else {
            return;
        };
        let positions = world.get_component_store::<Position>();
        for entity in world.entities().take(MAX_EMITTERS) {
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
    fn toggle_is_edge_detected() {
        let mut toggle = AudioDebugToggle::new(KeyCode::F11);
        let mut settings = AudioDebugSettings::default();
        assert!(toggle.update(true, &mut settings));
        assert!(settings.enabled);
        assert!(!toggle.update(true, &mut settings));
        assert!(settings.enabled);
        assert!(!toggle.update(false, &mut settings));
        assert!(toggle.update(true, &mut settings));
        assert!(!settings.enabled);
    }
}
