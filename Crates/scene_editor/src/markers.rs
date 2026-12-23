//! Always-on viewport markers for scene lights, physics sources, and audio
//! components.
//!
//! The scene editor draws these through the existing [`SceneGizmoLines`]
//! overlay so light positions, collider declarations, and positional audio
//! entities remain visible without enabling the separate debug render overlay.
//!
//! [`SceneGizmoLines`]: crate::SceneGizmoLines

use cgmath::{InnerSpace, Point3, Quaternion, Vector3};
use ignit_audio::{AudioListener, AudioSource};
use ignit_ecs::World;
use ignit_ecs_bridge::{ActiveCamera, CameraStore, LightDescriptor, Position};
use ignit_editor::EditorShell;
use ignit_light::LightType;
use ignit_physics::{BodyKind, PhysicsMarkerShape3D, PhysicsSourceMarkers3D};
use ignit_procgeo::scene::{
    SceneBuilder, SceneCollider, SceneMotion, ScenePhysics, SceneShape, TransformDef,
};

use crate::document::SceneEditorDocument;

/// Maximum number of line segments contributed by source markers before the
/// transform gizmo appends its own lines.
const MAX_SOURCE_MARKER_SEGMENTS: usize = 1024;
const RING_SEGMENTS: usize = 12;

const LIGHT_FALLBACK: [f32; 3] = [1.0, 0.95, 0.75];
const STATIC_COLOR: [f32; 3] = [0.30, 0.55, 0.95];
const DYNAMIC_COLOR: [f32; 3] = [0.30, 0.85, 0.45];
const KINEMATIC_COLOR: [f32; 3] = [0.95, 0.72, 0.25];
const SENSOR_COLOR: [f32; 3] = [0.95, 0.35, 0.90];
const SLEEPING_COLOR: [f32; 3] = [0.40, 0.44, 0.52];
const AUDIO_SOURCE_COLOR: [f32; 3] = [0.25, 0.82, 0.95];
const AUDIO_LISTENER_COLOR: [f32; 3] = [1.0, 0.84, 0.32];

/// Ensures the optional editor marker resources are installed.
pub(crate) fn ensure_source_marker_resources(world: &mut World) {
    if world.get_resource::<PhysicsSourceMarkers3D>().is_none() {
        world.insert_resource(PhysicsSourceMarkers3D::default());
    }
}

pub(crate) fn scene_source_lines(world: &World) -> Vec<[f32; 6]> {
    let mut lines = Vec::new();
    if let Some(shell) = world.get_resource::<EditorShell>()
        && let Some(document) = shell.active_document()
        && let Some(document) = document.as_any().downcast_ref::<SceneEditorDocument>()
    {
        append_physics_lines(document.scene(), &mut lines);
    }
    append_light_lines(world, &mut lines);
    append_physics_source_lines(world, &mut lines);
    append_audio_lines(world, &mut lines);
    lines
}

fn push_line(lines: &mut Vec<[f32; 6]>, start: Point3<f32>, end: Point3<f32>, color: [f32; 3]) {
    if lines.len() / 2 >= MAX_SOURCE_MARKER_SEGMENTS {
        return;
    }
    lines.push([start.x, start.y, start.z, color[0], color[1], color[2]]);
    lines.push([end.x, end.y, end.z, color[0], color[1], color[2]]);
}

fn push_ring_vectors(
    lines: &mut Vec<[f32; 6]>,
    center: Point3<f32>,
    u: Vector3<f32>,
    v: Vector3<f32>,
    segments: usize,
    color: [f32; 3],
) {
    let segments = segments.max(3);
    let mut previous = center + u;
    for index in 1..=segments {
        let angle = std::f32::consts::TAU * index as f32 / segments as f32;
        let (sin, cos) = angle.sin_cos();
        let next = center + u * cos + v * sin;
        push_line(lines, previous, next, color);
        previous = next;
    }
}

fn push_sphere_marker(
    lines: &mut Vec<[f32; 6]>,
    center: Point3<f32>,
    radius: f32,
    color: [f32; 3],
) {
    let radius = radius.max(0.05);
    let x = Vector3::unit_x() * radius;
    let y = Vector3::unit_y() * radius;
    let z = Vector3::unit_z() * radius;
    push_ring_vectors(lines, center, x, y, RING_SEGMENTS, color);
    push_ring_vectors(lines, center, x, z, RING_SEGMENTS, color);
    push_ring_vectors(lines, center, y, z, RING_SEGMENTS, color);
}

fn push_cross(lines: &mut Vec<[f32; 6]>, center: Point3<f32>, size: f32, color: [f32; 3]) {
    push_line(
        lines,
        center - Vector3::unit_x() * size,
        center + Vector3::unit_x() * size,
        color,
    );
    push_line(
        lines,
        center - Vector3::unit_y() * size,
        center + Vector3::unit_y() * size,
        color,
    );
    push_line(
        lines,
        center - Vector3::unit_z() * size,
        center + Vector3::unit_z() * size,
        color,
    );
}

fn perpendicular_basis(axis: Vector3<f32>) -> (Vector3<f32>, Vector3<f32>) {
    let helper = if axis.x.abs() < 0.9 {
        Vector3::unit_x()
    } else {
        Vector3::unit_y()
    };
    let u = axis.cross(helper).normalize();
    let v = axis.cross(u).normalize();
    (u, v)
}

fn visible_light_color(color: [f32; 3]) -> [f32; 3] {
    let peak = color.iter().copied().fold(0.0_f32, f32::max);
    if peak <= 1.0e-4 {
        return LIGHT_FALLBACK;
    }
    [
        (0.35 + 0.65 * (color[0] / peak)).clamp(0.0, 1.0),
        (0.35 + 0.65 * (color[1] / peak)).clamp(0.0, 1.0),
        (0.35 + 0.65 * (color[2] / peak)).clamp(0.0, 1.0),
    ]
}

fn append_light_lines(world: &World, lines: &mut Vec<[f32; 6]>) {
    let Some(descriptors) = world.get_component_store::<LightDescriptor>() else {
        return;
    };
    let Some(positions) = world.get_component_store::<Position>() else {
        return;
    };
    for entity in world.entities() {
        let Some(descriptor) = descriptors.get_component(entity.index) else {
            continue;
        };
        let Some(position) = positions.get_component(entity.index) else {
            continue;
        };
        let color =
            visible_light_color([descriptor.color.x, descriptor.color.y, descriptor.color.z]);
        let position = position.0;
        let mut direction = descriptor.direction;
        if direction.magnitude2() < 1.0e-6 {
            direction = Vector3::new(0.0, -1.0, 0.0);
        } else {
            direction = direction.normalize();
        }
        match descriptor.light_type {
            LightType::Point { .. } => {
                let radius = (descriptor.range * 0.06).clamp(0.35, 1.0);
                push_sphere_marker(lines, position, radius, color);
                push_cross(lines, position, radius * 0.35, color);
            }
            LightType::Directional { .. } => {
                let (u, v) = perpendicular_basis(direction);
                push_ring_vectors(lines, position, u * 0.38, v * 0.38, RING_SEGMENTS, color);
                let tip = position + direction * 2.2;
                push_line(lines, position, tip, color);
                let back = tip - direction * 0.38;
                for branch in [u, -u, v, -v] {
                    push_line(lines, tip, back + branch * 0.18, color);
                }
            }
            LightType::Spot {
                outer_cone_angle, ..
            } => {
                let length = (descriptor.range * 0.15).clamp(1.2, 3.0);
                let cone_angle = outer_cone_angle.clamp(0.05, 1.45);
                let radius = (length * cone_angle.tan()).clamp(0.18, 2.5);
                let (u, v) = perpendicular_basis(direction);
                let end_center = position + direction * length;
                push_ring_vectors(
                    lines,
                    end_center,
                    u * radius,
                    v * radius,
                    RING_SEGMENTS,
                    color,
                );
                for branch in [u, -u, v, -v] {
                    push_line(lines, position, end_center + branch * radius, color);
                }
            }
        }
    }
}

fn append_physics_lines(scene: &SceneBuilder, lines: &mut Vec<[f32; 6]>) {
    for entity in &scene.entities {
        let Some(physics) = &entity.physics else {
            continue;
        };
        append_physics_marker(entity.shape.clone(), &entity.transform, physics, lines);
    }
}

fn append_physics_marker(
    shape: SceneShape,
    transform: &TransformDef,
    physics: &ScenePhysics,
    lines: &mut Vec<[f32; 6]>,
) {
    let color = physics_color(
        physics.sensor,
        match physics.motion {
            SceneMotion::Static => BodyKind::Static,
            SceneMotion::Dynamic => BodyKind::Dynamic,
            SceneMotion::Kinematic => BodyKind::Kinematic,
        },
        false,
    );
    let center = Point3::new(
        transform.position[0],
        transform.position[1],
        transform.position[2],
    );
    let rotation = Quaternion::new(
        transform.rotation[0],
        transform.rotation[1],
        transform.rotation[2],
        transform.rotation[3],
    );
    let scale = Vector3::new(
        transform.scale[0].abs().max(1.0e-4),
        transform.scale[1].abs().max(1.0e-4),
        transform.scale[2].abs().max(1.0e-4),
    );
    let ax = rotation * Vector3::unit_x() * scale.x;
    let ay = rotation * Vector3::unit_y() * scale.y;
    let az = rotation * Vector3::unit_z() * scale.z;
    match physics.collider {
        SceneCollider::Auto => {
            let half = shape_half_extents(&shape);
            push_oriented_box(lines, center, [ax, ay, az], half, color);
        }
        SceneCollider::Cuboid { half_extents } => {
            push_oriented_box(lines, center, [ax, ay, az], half_extents, color);
        }
        SceneCollider::Ball { radius } => {
            let radius = radius.max(0.05);
            push_ring_vectors(
                lines,
                center,
                ax * radius,
                ay * radius,
                RING_SEGMENTS,
                color,
            );
            push_ring_vectors(
                lines,
                center,
                ax * radius,
                az * radius,
                RING_SEGMENTS,
                color,
            );
            push_ring_vectors(
                lines,
                center,
                ay * radius,
                az * radius,
                RING_SEGMENTS,
                color,
            );
        }
        SceneCollider::Capsule {
            half_height,
            radius,
        } => {
            let radius = radius.max(0.05);
            let half_height = half_height.max(0.0);
            let lower = center - ay * half_height;
            let upper = center + ay * half_height;
            let ax_radius = ax * radius;
            let az_radius = az * radius;
            for ring_center in [lower, upper] {
                push_ring_vectors(
                    lines,
                    ring_center,
                    ax_radius,
                    az_radius,
                    RING_SEGMENTS,
                    color,
                );
            }
            for branch in [ax_radius, -ax_radius, az_radius, -az_radius] {
                push_line(lines, lower + branch, upper + branch, color);
            }
        }
    }
    push_cross(lines, center, 0.16, color);
}

fn physics_color(sensor: bool, kind: BodyKind, sleeping: bool) -> [f32; 3] {
    if sensor {
        SENSOR_COLOR
    } else if sleeping {
        SLEEPING_COLOR
    } else {
        match kind {
            BodyKind::Static => STATIC_COLOR,
            BodyKind::Dynamic => DYNAMIC_COLOR,
            BodyKind::Kinematic => KINEMATIC_COLOR,
        }
    }
}

fn append_physics_source_lines(world: &World, lines: &mut Vec<[f32; 6]>) {
    let Some(markers) = world.get_resource::<PhysicsSourceMarkers3D>() else {
        return;
    };
    for marker in &markers.0 {
        let color = physics_color(marker.sensor, marker.kind, marker.sleeping);
        let center = marker.pose.position;
        let ax = marker.pose.rotation * Vector3::unit_x();
        let ay = marker.pose.rotation * Vector3::unit_y();
        let az = marker.pose.rotation * Vector3::unit_z();
        match &marker.shape {
            PhysicsMarkerShape3D::Cuboid { half_extents } => {
                push_oriented_box(
                    lines,
                    center,
                    [ax, ay, az],
                    [half_extents.x, half_extents.y, half_extents.z],
                    color,
                );
            }
            PhysicsMarkerShape3D::Ball { radius } => {
                let radius = radius.max(0.05);
                push_ring_vectors(
                    lines,
                    center,
                    ax * radius,
                    ay * radius,
                    RING_SEGMENTS,
                    color,
                );
                push_ring_vectors(
                    lines,
                    center,
                    ax * radius,
                    az * radius,
                    RING_SEGMENTS,
                    color,
                );
                push_ring_vectors(
                    lines,
                    center,
                    ay * radius,
                    az * radius,
                    RING_SEGMENTS,
                    color,
                );
            }
            PhysicsMarkerShape3D::Capsule {
                half_height,
                radius,
            } => {
                let radius = radius.max(0.05);
                let half_height = half_height.max(0.0);
                let lower = center - ay * half_height;
                let upper = center + ay * half_height;
                let ax_radius = ax * radius;
                let az_radius = az * radius;
                for ring_center in [lower, upper] {
                    push_ring_vectors(
                        lines,
                        ring_center,
                        ax_radius,
                        az_radius,
                        RING_SEGMENTS,
                        color,
                    );
                }
                for branch in [ax_radius, -ax_radius, az_radius, -az_radius] {
                    push_line(lines, lower + branch, upper + branch, color);
                }
            }
            PhysicsMarkerShape3D::ConvexPolygon { points } => {
                if points.is_empty() {
                    continue;
                }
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
                let offset = (max + min) * 0.5;
                let box_center = center + marker.pose.rotation * offset;
                push_oriented_box(
                    lines,
                    box_center,
                    [ax, ay, az],
                    [half.x.max(0.05), half.y.max(0.05), half.z.max(0.05)],
                    color,
                );
            }
        }
        push_cross(lines, center, 0.16, color);
    }
}

fn shape_half_extents(shape: &SceneShape) -> [f32; 3] {
    match shape {
        SceneShape::Plane { size, .. } => [size[0] * 0.5, 0.04, size[1] * 0.5],
        SceneShape::Box { size } => [size[0] * 0.5, size[1] * 0.5, size[2] * 0.5],
        SceneShape::UvSphere { radius, .. }
        | SceneShape::Icosphere { radius, .. }
        | SceneShape::Disk { radius, .. } => [*radius, *radius, *radius],
        SceneShape::Cylinder { radius, height, .. } | SceneShape::Cone { radius, height, .. } => {
            [*radius, *height * 0.5, *radius]
        }
        SceneShape::Torus {
            major_radius,
            minor_radius,
            ..
        } => [
            *major_radius + *minor_radius,
            *minor_radius,
            *major_radius + *minor_radius,
        ],
        SceneShape::Capsule { radius, height, .. } => [*radius, *height * 0.5 + *radius, *radius],
        SceneShape::Terrain {
            width,
            depth,
            height,
            ..
        } => [*width * 0.5, *height * 0.5, *depth * 0.5],
        SceneShape::Grid { width, depth, .. } => [*width * 0.5, 0.04, *depth * 0.5],
    }
}

fn push_oriented_box(
    lines: &mut Vec<[f32; 6]>,
    center: Point3<f32>,
    axes: [Vector3<f32>; 3],
    half_extents: [f32; 3],
    color: [f32; 3],
) {
    const CORNERS: [(f32, f32, f32); 8] = [
        (-1.0, -1.0, -1.0),
        (1.0, -1.0, -1.0),
        (1.0, 1.0, -1.0),
        (-1.0, 1.0, -1.0),
        (-1.0, -1.0, 1.0),
        (1.0, -1.0, 1.0),
        (1.0, 1.0, 1.0),
        (-1.0, 1.0, 1.0),
    ];
    const EDGES: [(usize, usize); 12] = [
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
    ];
    let corner = |sign: (f32, f32, f32)| {
        center
            + axes[0] * (sign.0 * half_extents[0].max(0.01))
            + axes[1] * (sign.1 * half_extents[1].max(0.01))
            + axes[2] * (sign.2 * half_extents[2].max(0.01))
    };
    let points = CORNERS.map(corner);
    for (start, end) in EDGES {
        push_line(lines, points[start], points[end], color);
    }
}

fn append_audio_lines(world: &World, lines: &mut Vec<[f32; 6]>) {
    let sources = world.get_component_store::<AudioSource>();
    let listeners = world.get_component_store::<AudioListener>();
    if sources.is_none() && listeners.is_none() {
        return;
    }
    let Some(positions) = world.get_component_store::<Position>() else {
        return;
    };
    let camera = camera_basis(world);
    for entity in world.entities() {
        let Some(position) = positions
            .get_component(entity.index)
            .map(|position| position.0)
        else {
            continue;
        };
        let (right, up, scale) = match camera {
            Some((camera_position, right, up)) => {
                let scale = ((camera_position - position).magnitude() * 0.03).clamp(0.25, 2.0);
                (right, up, scale)
            }
            None => (Vector3::unit_x(), Vector3::unit_y(), 0.45),
        };
        if sources
            .as_ref()
            .is_some_and(|store| store.get_component(entity.index).is_some())
        {
            push_audio_source_marker(
                lines,
                position,
                right * scale,
                up * scale,
                AUDIO_SOURCE_COLOR,
            );
        }
        if listeners.as_ref().is_some_and(|store| {
            store
                .get_component(entity.index)
                .is_some_and(|listener| listener.enabled)
        }) {
            push_audio_listener_marker(
                lines,
                position,
                right * scale,
                up * scale,
                AUDIO_LISTENER_COLOR,
            );
        }
    }
}

fn camera_basis(world: &World) -> Option<(Point3<f32>, Vector3<f32>, Vector3<f32>)> {
    let active = world.get_resource::<ActiveCamera>()?;
    let store = world.get_resource::<CameraStore>()?;
    let camera = store.get(active.0.index)?;
    let guard = camera.read().ok()?;
    let view = *guard.view_matrix();
    let right = Vector3::new(view.x.x, view.y.x, view.z.x);
    let up = Vector3::new(view.x.y, view.y.y, view.z.y);
    Some((guard.position(), right.normalize(), up.normalize()))
}

fn push_audio_source_marker(
    lines: &mut Vec<[f32; 6]>,
    center: Point3<f32>,
    right: Vector3<f32>,
    up: Vector3<f32>,
    color: [f32; 3],
) {
    let point = |x: f32, y: f32| center + right * x + up * y;
    for (a, b) in [
        ((-0.55, -0.25), (-0.22, -0.25)),
        ((-0.22, -0.25), (-0.22, 0.25)),
        ((-0.22, 0.25), (-0.55, 0.25)),
        ((-0.55, 0.25), (-0.55, -0.25)),
        ((-0.22, -0.25), (0.15, -0.55)),
        ((0.15, -0.55), (0.15, 0.55)),
        ((0.15, 0.55), (-0.22, 0.25)),
    ] {
        push_line(lines, point(a.0, a.1), point(b.0, b.1), color);
    }
}

fn push_audio_listener_marker(
    lines: &mut Vec<[f32; 6]>,
    center: Point3<f32>,
    right: Vector3<f32>,
    up: Vector3<f32>,
    color: [f32; 3],
) {
    let radius = 0.34;
    push_ring_vectors(
        lines,
        center,
        right * radius,
        up * radius,
        RING_SEGMENTS,
        color,
    );
    push_line(lines, center - right * 0.12, center + right * 0.12, color);
    push_line(lines, center - up * 0.12, center + up * 0.12, color);
}

#[cfg(test)]
mod tests {
    use super::*;
    use ignit_physics::{PhysicsMarker3D, PhysicsPose3D};
    use ignit_procgeo::scene::{EntityDescriptor, SceneMaterial, TransformDef};

    fn scene_document(scene: SceneBuilder) -> EditorShell {
        let mut shell = EditorShell::new();
        shell.open_document(Box::new(SceneEditorDocument::new(scene)), None);
        shell
    }

    #[test]
    fn ecs_lights_publish_markers_without_selection() {
        let mut world = World::new();
        world.spawn_bundle((
            Position::new(1.0, 2.0, 3.0),
            LightDescriptor::new_point(Vector3::new(1.0, 0.9, 0.8), 1.0),
        ));
        world.spawn_bundle((
            Position::new(0.0, 4.0, 0.0),
            LightDescriptor::new_directional(
                Vector3::new(0.0, -1.0, 0.0),
                Vector3::new(1.0, 1.0, 1.0),
                1.0,
            ),
        ));
        world.spawn_bundle((
            Position::new(2.0, 3.0, 1.0),
            LightDescriptor::new_spot(
                Vector3::new(1.0, 1.0, 1.0),
                1.0,
                Vector3::new(0.0, -1.0, 0.0),
                0.3,
                0.6,
            ),
        ));
        let lines = scene_source_lines(&world);
        assert!(!lines.is_empty());
        assert_eq!(lines.len() % 2, 0, "lines are vertex endpoint pairs");
        assert!(
            lines
                .iter()
                .all(|vertex| vertex[3..].iter().all(|c| c.is_finite()))
        );
    }

    #[test]
    fn physics_source_markers_publish_collider_markers() {
        let mut world = World::new();
        world.insert_resource(PhysicsSourceMarkers3D(vec![PhysicsMarker3D {
            pose: PhysicsPose3D::new(
                Point3::new(1.0, 2.0, 3.0),
                Quaternion::new(1.0, 0.0, 0.0, 0.0),
            ),
            shape: PhysicsMarkerShape3D::Cuboid {
                half_extents: Vector3::new(0.5, 0.5, 0.5),
            },
            kind: BodyKind::Dynamic,
            sensor: false,
            sleeping: false,
        }]));
        let lines = scene_source_lines(&world);
        assert!(!lines.is_empty());
        assert_eq!(lines.len() % 2, 0);
        assert!(
            lines
                .iter()
                .all(|vertex| (vertex[3] - DYNAMIC_COLOR[0]).abs() < 1.0e-5),
            "live physics collider markers use the dynamic color"
        );
    }

    #[test]
    fn physics_declarations_publish_collider_markers() {
        let mut scene = SceneBuilder::new();
        scene.materials.insert(
            "m".into(),
            SceneMaterial::Color {
                albedo: [0.5, 0.5, 0.5, 1.0],
                metallic: 0.0,
                roughness: 0.8,
            },
        );
        scene.entities.push(EntityDescriptor {
            id: Some("crate".into()),
            label: Some("Crate".into()),
            shape: SceneShape::Box {
                size: [1.0, 1.0, 1.0],
            },
            material: "m".into(),
            transform: TransformDef::default(),
            material_override: None,
            physics: Some(ScenePhysics {
                motion: SceneMotion::Dynamic,
                collider: SceneCollider::Cuboid {
                    half_extents: [0.5, 0.5, 0.5],
                },
                sensor: false,
                ..Default::default()
            }),
        });
        let mut world = World::new();
        world.insert_resource(scene_document(scene));
        let lines = scene_source_lines(&world);
        assert!(!lines.is_empty());
        assert_eq!(lines.len() % 2, 0);
        assert!(
            lines
                .iter()
                .all(|vertex| (vertex[3] - DYNAMIC_COLOR[0]).abs() < 1.0e-5),
            "dynamic collider markers use the dynamic color"
        );
    }

    #[test]
    fn audio_components_publish_source_and_listener_markers() {
        let mut world = World::new();
        world.spawn_bundle((
            Position::new(2.0, 1.0, -3.0),
            AudioSource::new("Audio/room.ogg"),
        ));
        world.spawn_bundle((Position::new(0.0, 1.5, 0.0), AudioListener::new()));
        let lines = scene_source_lines(&world);
        assert!(!lines.is_empty());
        assert_eq!(lines.len() % 2, 0);
        assert!(
            lines
                .iter()
                .any(|vertex| (vertex[3] - AUDIO_SOURCE_COLOR[0]).abs() < 1.0e-5)
        );
        assert!(
            lines
                .iter()
                .any(|vertex| (vertex[3] - AUDIO_LISTENER_COLOR[0]).abs() < 1.0e-5)
        );
    }
}
