//! Collider, body-axis, and contact-point debug rendering.
//!
//! [`PhysicsDebug2D`] is an opt-in module. It draws the state the solver has
//! after its last completed step — not the interpolated render pose — so the
//! overlay answers "what is the collider doing", not "what did the frame
//! interpolate to". Everything is drawn as world-space quads through the
//! existing [`Renderer2D`] pipeline.
//!
//! The module inserts [`PhysicsDebugSettings2D`], which can be edited at
//! runtime (including the [`enabled`](PhysicsDebugSettings2D::enabled) master
//! switch). The default master toggle is `Ctrl+F6`; `Ctrl+F7`–`Ctrl+F10`
//! toggle the collider, axis, contact, and sensor categories.

use cgmath::{InnerSpace, Point2, Vector2};
use ignit_2d::shape::CIRCLE_SEGMENTS;
use ignit_2d::{Camera2D, ColliderShape, Vertex2D};
use ignit_app::{LayerRenderer, Module, RenderLayer, RenderOverlayContext};
use ignit_ecs::{Commands, ComponentAccess, System, World};
use ignit_ecs_bridge::{
    ActiveCamera2D, Camera2DComponent, DeviceResource, InputModifiers, InputSnapshot,
    SurfaceFormatResource,
};
use ignit_physics::BodyKind;
use ignit_renderer::{Camera2DUniform, Renderer2D};
use wgpu::{BindGroup, Buffer, BufferDescriptor, BufferUsages, Device, Queue};
use winit::keyboard::{KeyCode, ModifiersState, PhysicalKey};

use crate::world::{DebugBody2D, DebugCollider2D, PhysicsWorld2D};

pub use ignit_physics::PhysicsDebugSettings2D;

/// Awake dynamic bodies.
const DYNAMIC_COLOR: [f32; 4] = [0.25, 0.85, 0.35, 0.9];
/// Kinematic bodies.
const KINEMATIC_COLOR: [f32; 4] = [0.25, 0.55, 1.0, 0.9];
/// Static level geometry.
const STATIC_COLOR: [f32; 4] = [0.75, 0.75, 0.8, 0.75];
/// Sensors, which report overlaps without pushing.
const SENSOR_COLOR: [f32; 4] = [1.0, 0.85, 0.2, 0.9];
/// Sleeping bodies, faded so motion stands out.
const SLEEPING_COLOR: [f32; 4] = [0.45, 0.45, 0.5, 0.7];
/// Contact points and normals.
const CONTACT_COLOR: [f32; 4] = [1.0, 0.25, 0.25, 1.0];
/// Local X axis.
const AXIS_X_COLOR: [f32; 4] = [1.0, 0.3, 0.3, 1.0];
/// Local Y axis.
const AXIS_Y_COLOR: [f32; 4] = [0.3, 1.0, 0.4, 1.0];

/// Toggle state for the debug overlay: the configured key and edge detection.
///
/// Edge detection lives here rather than in the system so the rising-edge
/// behaviour can be tested without faking window events.
#[derive(Debug, Clone, Copy)]
pub struct PhysicsDebugToggle2D {
    /// Key that flips [`PhysicsDebugSettings2D::enabled`].
    pub key: KeyCode,
    /// Modifiers that must be held with `key`.
    pub modifiers: ModifiersState,
    was_pressed: bool,
}

impl PhysicsDebugToggle2D {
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

    /// Applies one frame of key state.
    ///
    /// Returns `true` only on the frame the key goes down, so holding the key
    /// does not flicker the overlay.
    pub fn update(&mut self, pressed: bool, settings: &mut PhysicsDebugSettings2D) -> bool {
        let toggled = pressed && !self.was_pressed;
        if toggled {
            settings.enabled = !settings.enabled;
        }
        self.was_pressed = pressed;
        toggled
    }
}

/// Draws collisions, body axes, and contacts for [`PhysicsWorld2D`].
///
/// Register it after the 2D scene module. The overlay records into
/// [`RenderLayer::Debug`], so it draws over the scene and under the UI.
#[derive(Debug, Clone)]
pub struct PhysicsDebug2D {
    toggle_key: KeyCode,
    toggle_modifiers: ModifiersState,
}

impl Default for PhysicsDebug2D {
    fn default() -> Self {
        Self::new()
    }
}

impl PhysicsDebug2D {
    /// Creates the module with `Ctrl+F6` as the master toggle and drawing disabled.
    pub fn new() -> Self {
        Self {
            toggle_key: KeyCode::F6,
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

impl Module for PhysicsDebug2D {
    fn setup(&self, ecs: &mut World, _device: &Device, _queue: &Queue) -> Vec<Box<dyn System>> {
        if ecs.get_resource::<PhysicsDebugSettings2D>().is_none() {
            ecs.insert_resource(PhysicsDebugSettings2D::default());
        }
        if ecs.get_resource::<PhysicsDebugToggle2D>().is_none() {
            ecs.insert_resource(PhysicsDebugToggle2D::with_modifiers(
                self.toggle_key,
                self.toggle_modifiers,
            ));
        }

        vec![Box::new(PhysicsDebugToggleSystem2D::new())]
    }

    fn register_overlays(
        &self,
        ecs: &mut World,
        layer_renderers: &mut Vec<Box<dyn LayerRenderer>>,
    ) {
        let format = ecs
            .get_resource::<SurfaceFormatResource>()
            .map(|format| format.0)
            .unwrap_or(wgpu::TextureFormat::Bgra8UnormSrgb);

        let Some(device) = ecs.get_resource::<DeviceResource>() else {
            ignit_core::logging::warn!(
                "PhysicsDebug2D: no DeviceResource, skipping debug layer registration"
            );
            return;
        };

        layer_renderers.push(Box::new(PhysicsDebugOverlay2D::new(&device.0, format)));
    }
}

const SHORTCUT_KEYS: [KeyCode; 4] = [KeyCode::F7, KeyCode::F8, KeyCode::F9, KeyCode::F10];

fn apply_category_shortcut(settings: &mut PhysicsDebugSettings2D, index: usize) {
    match index {
        0 => settings.colliders = !settings.colliders,
        1 => settings.axes = !settings.axes,
        2 => settings.contacts = !settings.contacts,
        3 => settings.sensors = !settings.sensors,
        _ => {}
    }
}

/// Toggles [`PhysicsDebugSettings2D::enabled`] on a rising key edge.
struct PhysicsDebugToggleSystem2D {
    access: ComponentAccess,
    shortcut_was_pressed: [bool; 4],
}

impl PhysicsDebugToggleSystem2D {
    fn new() -> Self {
        Self {
            access: ComponentAccess::new()
                .reads::<InputModifiers>()
                .reads::<InputSnapshot>()
                .writes::<PhysicsDebugSettings2D>()
                .writes::<PhysicsDebugToggle2D>(),
            shortcut_was_pressed: [false; 4],
        }
    }
}

impl System for PhysicsDebugToggleSystem2D {
    fn name(&self) -> &str {
        "sys_physics_2d_debug_toggle"
    }

    fn access(&self) -> &ComponentAccess {
        &self.access
    }

    fn run(&mut self, world: &World, _commands: &mut Commands) {
        let modifiers = world
            .get_resource::<InputModifiers>()
            .map(|modifiers| *modifiers)
            .unwrap_or_default();
        let Some(input) = world.get_resource::<InputSnapshot>() else {
            return;
        };
        let key_down = |key: KeyCode| {
            input
                .0
                .button_state_any(&ignit_app::input::InputButton::Keyboard(PhysicalKey::Code(
                    key,
                )))
                .map(|(_, pressed)| pressed)
                .unwrap_or(false)
        };
        let Some((key, expected)) = world
            .get_resource::<PhysicsDebugToggle2D>()
            .map(|toggle| (toggle.key, toggle.modifiers))
        else {
            return;
        };
        let pressed = key_down(key) && modifiers.matches_exactly(expected);

        let Some(mut toggle) = world.get_resource_mut::<PhysicsDebugToggle2D>() else {
            return;
        };
        let Some(mut settings) = world.get_resource_mut::<PhysicsDebugSettings2D>() else {
            return;
        };
        toggle.update(pressed, &mut settings);
        let ctrl = modifiers.matches_exactly(ModifiersState::CONTROL);
        for (index, key) in SHORTCUT_KEYS.into_iter().enumerate() {
            let pressed = ctrl && key_down(key);
            if pressed && !self.shortcut_was_pressed[index] {
                apply_category_shortcut(&mut settings, index);
            }
            self.shortcut_was_pressed[index] = pressed;
        }
    }
}

/// Layer renderer that rebuilds the debug vertices every frame.
struct PhysicsDebugOverlay2D {
    renderer: Renderer2D,
    camera_buffer: Buffer,
    camera_bind_group: BindGroup,
    vertices: Vec<Vertex2D>,
}

impl PhysicsDebugOverlay2D {
    fn new(device: &Device, format: wgpu::TextureFormat) -> Self {
        let renderer = Renderer2D::new(device, format);
        let camera_buffer = device.create_buffer(&BufferDescriptor {
            label: Some("2D Physics Debug Camera Buffer"),
            size: std::mem::size_of::<Camera2DUniform>() as u64,
            usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let camera_bind_group = renderer.create_bind_group(device, &camera_buffer);

        Self {
            renderer,
            camera_buffer,
            camera_bind_group,
            vertices: Vec::new(),
        }
    }
}

impl LayerRenderer for PhysicsDebugOverlay2D {
    fn layer(&self) -> RenderLayer {
        RenderLayer::Debug
    }

    fn debug_name(&self) -> &str {
        "ignit-physics-2d-debug"
    }

    fn render(&mut self, ctx: RenderOverlayContext) {
        let Some(settings) = ctx.ecs.get_resource::<PhysicsDebugSettings2D>() else {
            return;
        };
        if !settings.enabled {
            return;
        }

        let (screen_width, screen_height) = ctx.screen_size;
        if screen_width <= 0.0 || screen_height <= 0.0 {
            return;
        }

        let Some(physics) = ctx.ecs.get_resource::<PhysicsWorld2D>() else {
            return;
        };
        if physics.body_count() == 0 {
            return;
        }

        let camera = active_camera(ctx.ecs);
        let world_per_pixel = world_per_pixel(&camera, screen_width, screen_height);

        self.vertices.clear();
        append_debug_vertices(&mut self.vertices, &settings, &physics, world_per_pixel);
        if self.vertices.is_empty() {
            return;
        }

        let view_projection = camera.build_view_projection_matrix(screen_width, screen_height);
        let uniform = Camera2DUniform {
            view_proj: view_projection.into(),
            screen_size: [screen_width, screen_height],
            _padding: [0.0; 2],
        };
        ctx.queue
            .write_buffer(&self.camera_buffer, 0, bytemuck::bytes_of(&uniform));

        let scene_viewport = ctx.scene_viewport;
        let Some(encoder) = ctx.encoder else {
            return;
        };

        self.renderer.upload(ctx.device, ctx.queue, &self.vertices);

        let mut render_pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("2D Physics Debug Pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: ctx.target_view,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
                depth_slice: None,
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        RenderOverlayContext::apply_viewport(&mut render_pass, scene_viewport);

        render_pass.set_pipeline(self.renderer.pipeline());
        render_pass.set_bind_group(0, &self.camera_bind_group, &[]);
        render_pass.set_vertex_buffer(0, self.renderer.vertex_buffer().slice(..));
        render_pass.draw(0..self.vertices.len() as u32, 0..1);
    }
}

/// Appends every enabled debug category to `out`.
///
/// Kept free of GPU state so the geometry can be checked in unit tests.
/// `world_per_pixel` converts screen-pixel sizes into world units so line
/// width stays constant on screen at any zoom.
fn append_debug_vertices(
    out: &mut Vec<Vertex2D>,
    settings: &PhysicsDebugSettings2D,
    physics: &PhysicsWorld2D,
    world_per_pixel: f32,
) {
    let line_width = settings.line_width.max(0.1) * world_per_pixel;

    if settings.colliders {
        for collider in physics.debug_colliders() {
            if collider.sensor && !settings.sensors {
                continue;
            }
            append_collider(out, &collider, line_width, collider_color(&collider));
        }
    }

    if settings.axes {
        for body in physics.debug_bodies() {
            append_axes(out, &body, settings.axis_length, line_width);
        }
    }

    if settings.contacts {
        let cross = settings.contact_size.max(0.0) * world_per_pixel;
        for contact in physics.debug_contacts() {
            let horizontal = Vector2::new(cross, 0.0);
            let vertical = Vector2::new(0.0, cross);
            push_line(
                out,
                contact.point - horizontal,
                contact.point + horizontal,
                line_width,
                CONTACT_COLOR,
            );
            push_line(
                out,
                contact.point - vertical,
                contact.point + vertical,
                line_width,
                CONTACT_COLOR,
            );
            push_line(
                out,
                contact.point,
                contact.point + contact.normal * settings.contact_normal_length.max(0.0),
                line_width,
                CONTACT_COLOR,
            );
        }
    }
}

fn collider_color(collider: &DebugCollider2D) -> [f32; 4] {
    if collider.sensor {
        return SENSOR_COLOR;
    }
    if collider.sleeping {
        return SLEEPING_COLOR;
    }

    match collider.kind {
        BodyKind::Dynamic => DYNAMIC_COLOR,
        BodyKind::Kinematic => KINEMATIC_COLOR,
        BodyKind::Static => STATIC_COLOR,
    }
}

fn append_collider(
    out: &mut Vec<Vertex2D>,
    collider: &DebugCollider2D,
    width: f32,
    color: [f32; 4],
) {
    match &collider.shape {
        ColliderShape::Cuboid { half_extents } => {
            let (x, y) = (half_extents.x.max(0.0), half_extents.y.max(0.0));
            let corners = [
                Vector2::new(-x, -y),
                Vector2::new(x, -y),
                Vector2::new(x, y),
                Vector2::new(-x, y),
            ];
            append_loop(out, collider.pose, &corners, width, color);
        }
        ColliderShape::Ball { radius } => {
            let radius = radius.max(0.0);
            let step = std::f32::consts::TAU / CIRCLE_SEGMENTS as f32;
            let mut previous = pose_point(collider.pose, Vector2::new(radius, 0.0));
            for segment in 1..=CIRCLE_SEGMENTS {
                let angle = segment as f32 * step;
                let current = pose_point(
                    collider.pose,
                    Vector2::new(radius * angle.cos(), radius * angle.sin()),
                );
                push_line(out, previous, current, width, color);
                previous = current;
            }
        }
        ColliderShape::ConvexPolygon { points } => {
            append_loop(out, collider.pose, points, width, color);
        }
    }
}

fn append_loop(
    out: &mut Vec<Vertex2D>,
    pose: ignit_physics::PhysicsPose2D,
    points: &[Vector2<f32>],
    width: f32,
    color: [f32; 4],
) {
    if points.len() < 2 {
        return;
    }

    for index in 0..points.len() {
        let a = pose_point(pose, points[index]);
        let b = pose_point(pose, points[(index + 1) % points.len()]);
        push_line(out, a, b, width, color);
    }
}

fn append_axes(out: &mut Vec<Vertex2D>, body: &DebugBody2D, length: f32, width: f32) {
    let length = length.max(0.0);
    let origin = body.pose.position;
    push_line(
        out,
        origin,
        pose_point(body.pose, Vector2::new(length, 0.0)),
        width,
        AXIS_X_COLOR,
    );
    push_line(
        out,
        origin,
        pose_point(body.pose, Vector2::new(0.0, length)),
        width,
        AXIS_Y_COLOR,
    );
}

fn pose_point(pose: ignit_physics::PhysicsPose2D, local: Vector2<f32>) -> Point2<f32> {
    let (sin, cos) = pose.rotation.sin_cos();
    pose.position + Vector2::new(local.x * cos - local.y * sin, local.x * sin + local.y * cos)
}

/// Appends one line as two triangles of `width` thickness.
fn push_line(out: &mut Vec<Vertex2D>, a: Point2<f32>, b: Point2<f32>, width: f32, color: [f32; 4]) {
    let delta = b - a;
    let length = delta.magnitude();
    if !length.is_finite() || length <= f32::EPSILON {
        return;
    }

    let half_width = width.max(0.0) * 0.5;
    let normal = Vector2::new(-delta.y, delta.x) / length * half_width;
    let (a0, a1) = (a - normal, a + normal);
    let (b0, b1) = (b - normal, b + normal);

    out.push(Vertex2D::new([a0.x, a0.y], color));
    out.push(Vertex2D::new([b0.x, b0.y], color));
    out.push(Vertex2D::new([b1.x, b1.y], color));
    out.push(Vertex2D::new([a0.x, a0.y], color));
    out.push(Vertex2D::new([b1.x, b1.y], color));
    out.push(Vertex2D::new([a1.x, a1.y], color));
}

fn active_camera(ecs: &World) -> Camera2D {
    let Some(active) = ecs.get_resource::<ActiveCamera2D>() else {
        return Camera2D::default();
    };

    ecs.get_component_store::<Camera2DComponent>()
        .and_then(|store| store.get_component(active.0.index).cloned())
        .map(|camera| camera.0)
        .unwrap_or_default()
}

/// World units covered by one screen pixel at the active camera's view plane.
fn world_per_pixel(camera: &Camera2D, screen_width: f32, screen_height: f32) -> f32 {
    let height = screen_height.max(1.0);
    camera.visible_world_size(screen_width.max(1.0), height).y / height
}

#[cfg(test)]
mod tests {
    use super::*;
    use ignit_physics::PhysicsPose2D;

    #[test]
    fn defaults_show_colliders_and_contacts() {
        let settings = PhysicsDebugSettings2D::default();
        assert!(!settings.enabled);
        assert!(settings.colliders);
        assert!(settings.contacts);
        assert!(settings.sensors);
        assert!(!settings.axes);
        assert!(settings.line_width > 0.0);
    }

    #[test]
    fn the_toggle_fires_once_per_key_press() {
        let mut toggle = PhysicsDebugToggle2D::new(KeyCode::F8);
        let mut settings = PhysicsDebugSettings2D::default();

        assert!(toggle.update(true, &mut settings));
        assert!(settings.enabled);
        assert!(!toggle.update(true, &mut settings));
        assert!(settings.enabled);

        assert!(!toggle.update(false, &mut settings));
        assert!(settings.enabled);

        assert!(toggle.update(true, &mut settings));
        assert!(!settings.enabled);
    }

    #[test]
    fn ctrl_category_shortcuts_flip_each_category() {
        let mut settings = PhysicsDebugSettings2D::default();
        for index in 0..4 {
            let before = (
                settings.colliders,
                settings.axes,
                settings.contacts,
                settings.sensors,
            );
            apply_category_shortcut(&mut settings, index);
            let after = (
                settings.colliders,
                settings.axes,
                settings.contacts,
                settings.sensors,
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

    #[test]
    fn a_line_becomes_two_triangles() {
        let mut vertices = Vec::new();
        push_line(
            &mut vertices,
            Point2::new(0.0, 0.0),
            Point2::new(1.0, 0.0),
            0.1,
            [1.0; 4],
        );

        assert_eq!(vertices.len(), 6);
        for vertex in &vertices {
            assert!(
                (vertex.position[0] - 0.0).abs() < 1e-6 || (vertex.position[0] - 1.0).abs() < 1e-6
            );
            assert!((vertex.position[1].abs() - 0.05).abs() < 1e-6);
        }
    }

    #[test]
    fn degenerate_lines_are_skipped() {
        let mut vertices = Vec::new();
        push_line(
            &mut vertices,
            Point2::new(1.0, 1.0),
            Point2::new(1.0, 1.0),
            0.1,
            [1.0; 4],
        );
        assert!(vertices.is_empty());
    }

    #[test]
    fn pose_points_rotate_around_the_pose() {
        let pose = PhysicsPose2D::new(Point2::new(2.0, 3.0), std::f32::consts::FRAC_PI_2);
        let rotated = pose_point(pose, Vector2::new(1.0, 0.0));
        assert!((rotated.x - 2.0).abs() < 1e-6);
        assert!((rotated.y - 4.0).abs() < 1e-6);
    }

    #[test]
    fn a_cuboid_outline_has_four_edges() {
        let collider = DebugCollider2D {
            entity: ignit_ecs::Entity::new(0, 0),
            pose: PhysicsPose2D::from_position(Point2::new(1.0, 2.0)),
            shape: ColliderShape::Cuboid {
                half_extents: Vector2::new(0.5, 0.25),
            },
            kind: BodyKind::Static,
            sensor: false,
            sleeping: false,
        };

        let mut vertices = Vec::new();
        append_collider(&mut vertices, &collider, 0.02, [1.0; 4]);
        assert_eq!(vertices.len(), 4 * 6);
    }

    #[test]
    fn a_sensor_can_be_hidden() {
        let mut collider = DebugCollider2D {
            entity: ignit_ecs::Entity::new(0, 0),
            pose: PhysicsPose2D::default(),
            shape: ColliderShape::Ball { radius: 0.5 },
            kind: BodyKind::Static,
            sensor: true,
            sleeping: false,
        };

        assert_eq!(collider_color(&collider), SENSOR_COLOR);
        collider.sensor = false;
        assert_eq!(collider_color(&collider), STATIC_COLOR);
        collider.kind = BodyKind::Dynamic;
        assert_eq!(collider_color(&collider), DYNAMIC_COLOR);
        collider.sleeping = true;
        assert_eq!(collider_color(&collider), SLEEPING_COLOR);
    }

    fn physics_world() -> PhysicsWorld2D {
        use crate::components::{Collider2D, RigidBody2D};

        let mut world = PhysicsWorld2D::new();
        world
            .insert_body(
                ignit_ecs::Entity::new(0, 0),
                &RigidBody2D::fixed(),
                PhysicsPose2D::from_position(Point2::new(0.0, -0.5)),
            )
            .unwrap();
        world.attach_collider(
            ignit_ecs::Entity::new(0, 0),
            &Collider2D::new(ColliderShape::Cuboid {
                half_extents: Vector2::new(5.0, 0.5),
            }),
        );
        world
    }

    #[test]
    fn the_overlay_follows_its_category_switches() {
        let mut world = physics_world();
        world.step();

        let mut settings = PhysicsDebugSettings2D {
            enabled: true,
            ..PhysicsDebugSettings2D::default()
        };

        let mut vertices = Vec::new();
        append_debug_vertices(&mut vertices, &settings, &world, 0.01);
        assert!(!vertices.is_empty(), "colliders must produce geometry");

        settings.colliders = false;
        settings.contacts = false;
        vertices.clear();
        append_debug_vertices(&mut vertices, &settings, &world, 0.01);
        assert!(vertices.is_empty(), "all categories are off");

        settings.axes = true;
        append_debug_vertices(&mut vertices, &settings, &world, 0.01);
        assert!(!vertices.is_empty(), "axes must produce geometry");
    }

    #[test]
    fn hidden_sensors_produce_no_outline() {
        use crate::components::{Collider2D, RigidBody2D};

        let mut world = PhysicsWorld2D::new();
        world
            .insert_body(
                ignit_ecs::Entity::new(0, 0),
                &RigidBody2D::fixed(),
                PhysicsPose2D::default(),
            )
            .unwrap();
        world.attach_collider(
            ignit_ecs::Entity::new(0, 0),
            &Collider2D::new(ColliderShape::Ball { radius: 1.0 }).as_sensor(),
        );

        let settings = PhysicsDebugSettings2D {
            enabled: true,
            sensors: false,
            contacts: false,
            ..PhysicsDebugSettings2D::default()
        };
        let mut vertices = Vec::new();
        append_debug_vertices(&mut vertices, &settings, &world, 0.01);
        assert!(vertices.is_empty(), "a hidden sensor must not draw");
    }
}
