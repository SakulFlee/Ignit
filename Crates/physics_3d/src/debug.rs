//! Collider, body-axis, and contact-point debug rendering for 3D.
//!
//! [`PhysicsDebug3D`] is an opt-in module. It fills
//! [`DebugLineSegments`] with world-space
//! line vertices; `DebugModule` appends them to its normal debug pass. The
//! overlay reads snapshots taken from Rapier after the last completed step, not
//! the interpolated render pose.
//!
//! The default master toggle is `Ctrl+F1`; `Ctrl+F2`–`Ctrl+F5` toggle the
//! collider, axis, contact, and sensor categories. The settings resource can
//! also be edited directly.

use cgmath::{InnerSpace, Point3, Vector3};
use ignit_app::Module;
use ignit_debug_render::DebugLineSegments;
use ignit_ecs::{Commands, ComponentAccess, System, World};
use ignit_ecs_bridge::{InputModifiers, InputSnapshot};
use ignit_physics::{BodyKind, PhysicsPose3D};
use wgpu::{Device, Queue};
use winit::keyboard::{KeyCode, ModifiersState, PhysicalKey};

pub use ignit_physics::PhysicsDebugSettings3D;

use crate::components::ColliderShape3D;
use crate::world::{DebugCollider3D, PhysicsWorld3D};

const DYNAMIC_COLOR: [f32; 3] = [0.25, 0.95, 0.4];
const KINEMATIC_COLOR: [f32; 3] = [0.3, 0.55, 1.0];
const STATIC_COLOR: [f32; 3] = [0.7, 0.72, 0.78];
const SENSOR_COLOR: [f32; 3] = [1.0, 0.85, 0.2];
const SLEEPING_COLOR: [f32; 3] = [0.35, 0.38, 0.42];
const CONTACT_COLOR: [f32; 3] = [1.0, 0.35, 0.25];

/// Edge-detected toggle for [`PhysicsDebugSettings3D::enabled`].
#[derive(Debug, Clone, Copy)]
pub struct PhysicsDebugToggle3D {
    pub key: KeyCode,
    pub modifiers: ModifiersState,
    was_pressed: bool,
}

impl PhysicsDebugToggle3D {
    pub fn new(key: KeyCode) -> Self {
        Self {
            key,
            modifiers: ModifiersState::empty(),
            was_pressed: false,
        }
    }

    /// Creates a toggle that requires `modifiers` to be held.
    pub fn with_modifiers(key: KeyCode, modifiers: ModifiersState) -> Self {
        Self {
            key,
            modifiers,
            was_pressed: false,
        }
    }

    pub fn update(&mut self, pressed: bool, settings: &mut PhysicsDebugSettings3D) -> bool {
        let toggled = pressed && !self.was_pressed;
        if toggled {
            settings.enabled = !settings.enabled;
        }
        self.was_pressed = pressed;
        toggled
    }
}

/// Draws 3D colliders, body axes, and contacts through the debug renderer.
#[derive(Debug, Clone)]
pub struct PhysicsDebug3D {
    toggle_key: KeyCode,
    toggle_modifiers: ModifiersState,
}

impl Default for PhysicsDebug3D {
    fn default() -> Self {
        Self::new()
    }
}

impl PhysicsDebug3D {
    /// Creates the module with `Ctrl+F1` as the master toggle and drawing disabled.
    pub fn new() -> Self {
        Self {
            toggle_key: KeyCode::F1,
            toggle_modifiers: ModifiersState::CONTROL,
        }
    }

    /// Replaces the master toggle key and removes its modifier requirement.
    pub fn with_toggle_key(mut self, key: KeyCode) -> Self {
        self.toggle_key = key;
        self.toggle_modifiers = ModifiersState::empty();
        self
    }

    /// Replaces the master toggle key and requires `modifiers` to be held.
    pub fn with_toggle_modifiers(mut self, key: KeyCode, modifiers: ModifiersState) -> Self {
        self.toggle_key = key;
        self.toggle_modifiers = modifiers;
        self
    }
}

impl Module for PhysicsDebug3D {
    fn setup(&self, ecs: &mut World, _device: &Device, _queue: &Queue) -> Vec<Box<dyn System>> {
        if ecs.get_resource::<PhysicsDebugSettings3D>().is_none() {
            ecs.insert_resource(PhysicsDebugSettings3D::default());
        }
        if ecs.get_resource::<PhysicsDebugToggle3D>().is_none() {
            ecs.insert_resource(PhysicsDebugToggle3D::with_modifiers(
                self.toggle_key,
                self.toggle_modifiers,
            ));
        }
        if ecs.get_resource::<DebugLineSegments>().is_none() {
            ecs.insert_resource(DebugLineSegments::default());
        }

        vec![Box::new(PhysicsDebugSystem3D::new())]
    }
}

const SHORTCUT_KEYS: [KeyCode; 4] = [KeyCode::F2, KeyCode::F3, KeyCode::F4, KeyCode::F5];

fn apply_category_shortcut(settings: &mut PhysicsDebugSettings3D, index: usize) {
    match index {
        0 => settings.colliders = !settings.colliders,
        1 => settings.axes = !settings.axes,
        2 => settings.contacts = !settings.contacts,
        3 => settings.sensors = !settings.sensors,
        _ => {}
    }
}

struct PhysicsDebugSystem3D {
    access: ComponentAccess,
    shortcut_was_pressed: [bool; 4],
}

impl PhysicsDebugSystem3D {
    fn new() -> Self {
        Self {
            access: ComponentAccess::new()
                .reads::<InputModifiers>()
                .reads::<InputSnapshot>()
                .reads::<PhysicsWorld3D>()
                .writes::<PhysicsDebugSettings3D>()
                .writes::<PhysicsDebugToggle3D>()
                .writes::<DebugLineSegments>(),
            shortcut_was_pressed: [false; 4],
        }
    }
}

impl System for PhysicsDebugSystem3D {
    fn name(&self) -> &str {
        "sys_physics_3d_debug"
    }

    fn access(&self) -> &ComponentAccess {
        &self.access
    }

    fn run(&mut self, world: &World, _commands: &mut Commands) {
        let Some(mut settings) = world.get_resource_mut::<PhysicsDebugSettings3D>() else {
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

        // Copy the key out of the toggle resource before taking its write lock
        // below. Holding the read guard across `get_resource_mut` for the same
        // resource deadlocks on the `RwLock`, which would stall the whole frame.
        let toggle = world
            .get_resource::<PhysicsDebugToggle3D>()
            .map(|toggle| (toggle.key, toggle.modifiers));
        let pressed = toggle
            .is_some_and(|(key, expected)| key_down(key) && modifiers.matches_exactly(expected));
        if let Some(mut toggle) = world.get_resource_mut::<PhysicsDebugToggle3D>() {
            toggle.update(pressed, &mut settings);
        }
        let ctrl = modifiers.matches_exactly(ModifiersState::CONTROL);
        for (index, key) in SHORTCUT_KEYS.into_iter().enumerate() {
            let pressed = ctrl && key_down(key);
            if pressed && !self.shortcut_was_pressed[index] {
                apply_category_shortcut(&mut settings, index);
            }
            self.shortcut_was_pressed[index] = pressed;
        }

        let Some(mut lines) = world.get_resource_mut::<DebugLineSegments>() else {
            return;
        };
        lines.0.clear();
        if !settings.enabled {
            return;
        }

        let Some(physics) = world.get_resource::<PhysicsWorld3D>() else {
            return;
        };

        if settings.colliders || settings.axes {
            for collider in physics.debug_colliders() {
                if collider.sensor && !settings.sensors {
                    continue;
                }
                if settings.colliders {
                    let color = collider_color(&collider);
                    append_shape(&mut lines.0, &collider, color);
                }
                if settings.axes {
                    append_axes(&mut lines.0, &collider.pose, settings.axis_length);
                }
            }
        }

        if settings.contacts {
            for contact in physics.debug_contacts() {
                append_contact(&mut lines.0, &contact, settings.contact_size);
            }
        }
    }
}

fn collider_color(collider: &DebugCollider3D) -> [f32; 3] {
    if collider.sensor {
        SENSOR_COLOR
    } else if collider.sleeping {
        SLEEPING_COLOR
    } else {
        match collider.kind {
            BodyKind::Dynamic => DYNAMIC_COLOR,
            BodyKind::Kinematic => KINEMATIC_COLOR,
            BodyKind::Static => STATIC_COLOR,
        }
    }
}

fn append_shape(out: &mut Vec<[f32; 6]>, collider: &DebugCollider3D, color: [f32; 3]) {
    match &collider.shape {
        ColliderShape3D::Cuboid { half_extents } => {
            append_box(out, &collider.pose, *half_extents, color)
        }
        ColliderShape3D::Ball { radius } => append_sphere(out, &collider.pose, *radius, color),
        ColliderShape3D::Capsule {
            half_height,
            radius,
        } => append_capsule(out, &collider.pose, *half_height, *radius, color),
        ColliderShape3D::ConvexPolygon { points } => {
            let mut min = Vector3::new(f32::INFINITY, f32::INFINITY, f32::INFINITY);
            let mut max = Vector3::new(f32::NEG_INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY);
            for point in points {
                min.x = min.x.min(point.x);
                min.y = min.y.min(point.y);
                min.z = min.z.min(point.z);
                max.x = max.x.max(point.x);
                max.y = max.y.max(point.y);
                max.z = max.z.max(point.z);
            }
            let half = (max - min) * 0.5;
            let center = (max + min) * 0.5;
            let mut pose = collider.pose;
            pose.position += collider.pose.rotation * center;
            append_box(out, &pose, half, color);
        }
    }
}

fn append_box(out: &mut Vec<[f32; 6]>, pose: &PhysicsPose3D, half: Vector3<f32>, color: [f32; 3]) {
    let corners = [
        Vector3::new(-half.x, -half.y, -half.z),
        Vector3::new(half.x, -half.y, -half.z),
        Vector3::new(half.x, half.y, -half.z),
        Vector3::new(-half.x, half.y, -half.z),
        Vector3::new(-half.x, -half.y, half.z),
        Vector3::new(half.x, -half.y, half.z),
        Vector3::new(half.x, half.y, half.z),
        Vector3::new(-half.x, half.y, half.z),
    ];
    let world: Vec<Point3<f32>> = corners
        .iter()
        .map(|corner| pose.position + pose.rotation * *corner)
        .collect();

    for (a, b) in [
        (0, 1),
        (1, 2),
        (2, 3),
        (3, 0),
        (4, 5),
        (5, 6),
        (6, 7),
        (7, 4),
        (0, 4),
        (1, 5),
        (2, 6),
        (3, 7),
    ] {
        push_line(out, world[a], world[b], color);
    }
}

fn append_sphere(out: &mut Vec<[f32; 6]>, pose: &PhysicsPose3D, radius: f32, color: [f32; 3]) {
    let radius = radius.max(0.0);
    let center = pose.position;
    let x = pose.rotation * Vector3::unit_x() * radius;
    let y = pose.rotation * Vector3::unit_y() * radius;
    let z = pose.rotation * Vector3::unit_z() * radius;

    append_circle(out, center, x, y, color);
    append_circle(out, center, y, z, color);
    append_circle(out, center, z, x, color);
}

fn append_capsule(
    out: &mut Vec<[f32; 6]>,
    pose: &PhysicsPose3D,
    half_height: f32,
    radius: f32,
    color: [f32; 3],
) {
    let half_height = half_height.max(0.0);
    let radius = radius.max(0.0);
    let up = pose.rotation * Vector3::unit_y();
    let right = pose.rotation * Vector3::unit_x() * radius;
    let forward = pose.rotation * Vector3::unit_z() * radius;
    let top = pose.position + up * half_height;
    let bottom = pose.position - up * half_height;

    append_circle(out, top, right, forward, color);
    append_circle(out, bottom, right, forward, color);
    for offset in [right, -right, forward, -forward] {
        push_line(out, top + offset, bottom + offset, color);
    }
    // Hemispheres: a half circle in each vertical plane.
    for axis in [right, forward] {
        append_circle(out, top, axis, up * radius, color);
        append_circle(out, bottom, axis, up * radius, color);
    }
}

fn append_circle(
    out: &mut Vec<[f32; 6]>,
    center: Point3<f32>,
    axis_a: Vector3<f32>,
    axis_b: Vector3<f32>,
    color: [f32; 3],
) {
    const SEGMENTS: usize = 16;
    let mut previous = center + axis_a;
    for index in 1..=SEGMENTS {
        let angle = index as f32 / SEGMENTS as f32 * std::f32::consts::TAU;
        let point = center + axis_a * angle.cos() + axis_b * angle.sin();
        push_line(out, previous, point, color);
        previous = point;
    }
}

fn append_axes(out: &mut Vec<[f32; 6]>, pose: &PhysicsPose3D, length: f32) {
    let length = length.max(0.0);
    let origin = pose.position;
    push_line(
        out,
        origin,
        origin + pose.rotation * Vector3::unit_x() * length,
        [1.0, 0.2, 0.2],
    );
    push_line(
        out,
        origin,
        origin + pose.rotation * Vector3::unit_y() * length,
        [0.2, 1.0, 0.2],
    );
    push_line(
        out,
        origin,
        origin + pose.rotation * Vector3::unit_z() * length,
        [0.2, 0.4, 1.0],
    );
}

fn append_contact(out: &mut Vec<[f32; 6]>, contact: &crate::world::DebugContact3D, size: f32) {
    let size = size.max(0.0);
    let point = contact.point;
    push_line(
        out,
        point - Vector3::unit_x() * size,
        point + Vector3::unit_x() * size,
        CONTACT_COLOR,
    );
    push_line(
        out,
        point - Vector3::unit_y() * size,
        point + Vector3::unit_y() * size,
        CONTACT_COLOR,
    );
    push_line(
        out,
        point - Vector3::unit_z() * size,
        point + Vector3::unit_z() * size,
        CONTACT_COLOR,
    );
    push_line(
        out,
        point,
        point + contact.normal.normalize() * size * 3.0,
        CONTACT_COLOR,
    );
}

fn push_line(out: &mut Vec<[f32; 6]>, a: Point3<f32>, b: Point3<f32>, color: [f32; 3]) {
    out.push([a.x, a.y, a.z, color[0], color[1], color[2]]);
    out.push([b.x, b.y, b.z, color[0], color[1], color[2]]);
}

#[cfg(test)]
mod tests {
    use super::*;
    use ignit_ecs::Entity;

    fn collider(shape: ColliderShape3D, kind: BodyKind) -> DebugCollider3D {
        DebugCollider3D {
            entity: Entity::new(0, 0),
            pose: PhysicsPose3D::default(),
            shape,
            kind,
            sensor: false,
            sleeping: false,
        }
    }

    #[test]
    fn a_cuboid_produces_twelve_edges() {
        let mut lines = Vec::new();
        append_shape(
            &mut lines,
            &collider(
                ColliderShape3D::Cuboid {
                    half_extents: Vector3::new(1.0, 2.0, 3.0),
                },
                BodyKind::Static,
            ),
            STATIC_COLOR,
        );
        assert_eq!(lines.len(), 12 * 2);
    }

    #[test]
    fn a_ball_produces_three_circles() {
        let mut lines = Vec::new();
        append_shape(
            &mut lines,
            &collider(ColliderShape3D::Ball { radius: 1.0 }, BodyKind::Dynamic),
            DYNAMIC_COLOR,
        );
        assert_eq!(lines.len(), 3 * 16 * 2);
    }

    #[test]
    fn a_capsule_produces_rings_and_sides() {
        let mut lines = Vec::new();
        append_shape(
            &mut lines,
            &collider(
                ColliderShape3D::Capsule {
                    half_height: 1.0,
                    radius: 0.5,
                },
                BodyKind::Kinematic,
            ),
            KINEMATIC_COLOR,
        );
        // Two cap rings, four hemisphere rings, and four side lines.
        assert_eq!(lines.len(), (6 * 16 + 4) * 2);
    }

    #[test]
    fn colours_follow_kind_sensor_and_sleep() {
        let mut sample = collider(ColliderShape3D::Ball { radius: 1.0 }, BodyKind::Dynamic);
        assert_eq!(collider_color(&sample), DYNAMIC_COLOR);
        sample.sensor = true;
        assert_eq!(collider_color(&sample), SENSOR_COLOR);
        sample.sensor = false;
        sample.sleeping = true;
        assert_eq!(collider_color(&sample), SLEEPING_COLOR);
        sample.sleeping = false;
        sample.kind = BodyKind::Kinematic;
        assert_eq!(collider_color(&sample), KINEMATIC_COLOR);
        sample.kind = BodyKind::Static;
        assert_eq!(collider_color(&sample), STATIC_COLOR);
    }

    #[test]
    fn the_debug_system_does_not_deadlock_on_its_toggle() {
        use std::sync::mpsc;
        use std::time::Duration;

        // A read guard on the toggle must not be alive while the system takes
        // the toggle's write lock. Run the system on a worker so a regression
        // fails the test instead of hanging the test harness.
        let (finished, finished_rx) = mpsc::channel();
        std::thread::spawn(move || {
            let mut world = World::new();
            world.insert_resource(PhysicsDebugSettings3D::default());
            world.insert_resource(PhysicsDebugToggle3D::new(KeyCode::F9));
            world.insert_resource(DebugLineSegments::default());
            world.insert_resource(InputSnapshot(ignit_app::input::InputState::new()));

            let mut system = PhysicsDebugSystem3D::new();
            let mut commands = Commands::new();
            system.run(&world, &mut commands);
            let _ = finished.send(());
        });

        assert!(
            finished_rx.recv_timeout(Duration::from_secs(2)).is_ok(),
            "the 3D physics debug system deadlocked on its own toggle resource"
        );
    }

    #[test]
    fn the_toggle_fires_once_per_press() {
        let mut toggle = PhysicsDebugToggle3D::new(KeyCode::F9);
        let mut settings = PhysicsDebugSettings3D::default();

        assert!(toggle.update(true, &mut settings));
        assert!(settings.enabled);
        assert!(!toggle.update(true, &mut settings));
        assert!(!toggle.update(false, &mut settings));
        assert!(toggle.update(true, &mut settings));
        assert!(!settings.enabled);
    }
}
