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
use ignit_ecs_bridge::Position;
use ignit_editor::EditorShell;
use ignit_procgeo::scene::{
    SceneBuilder, SceneCollider, SceneLight, SceneLightKind, SceneMotion, ScenePhysics, SceneShape,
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
const AUDIO_SOURCE_COLOR: [f32; 3] = [0.25, 0.82, 0.95];
const AUDIO_LISTENER_COLOR: [f32; 3] = [1.0, 0.84, 0.32];

pub(crate) fn scene_source_lines(world: &World) -> Vec<[f32; 6]> {
    let mut lines = Vec::new();
    if let Some(shell) = world.get_resource::<EditorShell>()
        && let Some(document) = shell.active_document()
        && let Some(document) = document.as_any().downcast_ref::<SceneEditorDocument>()
    {
        let scene = document.scene();
        append_light_lines(scene, &mut lines);
        append_physics_lines(scene, &mut lines);
    }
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

fn append_light_lines(scene: &SceneBuilder, lines: &mut Vec<[f32; 6]>) {
    for light in &scene.lights {
        append_light_marker(light, lines);
    }
}

fn append_light_marker(light: &SceneLight, lines: &mut Vec<[f32; 6]>) {
    let color = visible_light_color(light.color);
    let position = Point3::new(light.position[0], light.position[1], light.position[2]);
    let mut direction = Vector3::new(light.direction[0], light.direction[1], light.direction[2]);
    if direction.magnitude2() < 1.0e-6 {
        direction = Vector3::new(0.0, -1.0, 0.0);
    } else {
        direction = direction.normalize();
    }
    match light.kind {
        SceneLightKind::Point => {
            let radius = (light.range * 0.06).clamp(0.35, 1.0);
            push_sphere_marker(lines, position, radius, color);
            push_cross(lines, position, radius * 0.35, color);
        }
        SceneLightKind::Directional => {
            let (u, v) = perpendicular_basis(direction);
            push_ring_vectors(lines, position, u * 0.38, v * 0.38, RING_SEGMENTS, color);
            let tip = position + direction * 2.2;
            push_line(lines, position, tip, color);
            let back = tip - direction * 0.38;
            for branch in [u, -u, v, -v] {
                push_line(lines, tip, back + branch * 0.18, color);
            }
        }
        SceneLightKind::Spot => {
            let length = (light.range * 0.15).clamp(1.2, 3.0);
            let cone_angle = light.outer_cone_angle.clamp(0.05, 1.45);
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
    transform: &ignit_procgeo::scene::TransformDef,
    physics: &ScenePhysics,
    lines: &mut Vec<[f32; 6]>,
) {
    let color = if physics.sensor {
        SENSOR_COLOR
    } else {
        match physics.motion {
            SceneMotion::Static => STATIC_COLOR,
            SceneMotion::Dynamic => DYNAMIC_COLOR,
            SceneMotion::Kinematic => KINEMATIC_COLOR,
        }
    };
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
    for entity in world.entities() {
        let Some(position) = positions
            .get_component(entity.index)
            .map(|position| position.0)
        else {
            continue;
        };
        if sources
            .as_ref()
            .is_some_and(|store| store.get_component(entity.index).is_some())
        {
            push_audio_source_marker(lines, position, AUDIO_SOURCE_COLOR);
        }
        if listeners.as_ref().is_some_and(|store| {
            store
                .get_component(entity.index)
                .is_some_and(|listener| listener.enabled)
        }) {
            push_audio_listener_marker(lines, position, AUDIO_LISTENER_COLOR);
        }
    }
}

fn push_audio_source_marker(lines: &mut Vec<[f32; 6]>, center: Point3<f32>, color: [f32; 3]) {
    let inner = 0.18;
    let points = [
        center + Vector3::new(inner, 0.0, 0.0),
        center + Vector3::new(0.0, 0.0, inner),
        center - Vector3::new(inner, 0.0, 0.0),
        center - Vector3::new(0.0, 0.0, inner),
    ];
    for index in 0..points.len() {
        push_line(
            lines,
            points[index],
            points[(index + 1) % points.len()],
            color,
        );
    }
    for radius in [0.42, 0.68] {
        push_ring_vectors(
            lines,
            center,
            Vector3::unit_x() * radius,
            Vector3::unit_z() * radius,
            RING_SEGMENTS,
            color,
        );
    }
    push_line(
        lines,
        center - Vector3::unit_y() * 0.32,
        center + Vector3::unit_y() * 0.32,
        color,
    );
}

fn push_audio_listener_marker(lines: &mut Vec<[f32; 6]>, center: Point3<f32>, color: [f32; 3]) {
    let radius = 0.32;
    push_ring_vectors(
        lines,
        center,
        Vector3::unit_x() * radius,
        Vector3::unit_z() * radius,
        RING_SEGMENTS,
        color,
    );
    push_cross(lines, center, radius * 0.55, color);
    push_line(
        lines,
        center + Vector3::unit_y() * radius,
        center - Vector3::unit_y() * radius,
        color,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use ignit_procgeo::scene::{EntityDescriptor, SceneMaterial, TransformDef};

    fn scene_with_lights() -> SceneBuilder {
        let mut scene = SceneBuilder::new();
        scene.lights.push(SceneLight {
            id: Some("point".into()),
            kind: SceneLightKind::Point,
            position: [1.0, 2.0, 3.0],
            ..Default::default()
        });
        scene.lights.push(SceneLight {
            id: Some("directional".into()),
            kind: SceneLightKind::Directional,
            ..Default::default()
        });
        scene.lights.push(SceneLight {
            id: Some("spot".into()),
            kind: SceneLightKind::Spot,
            ..Default::default()
        });
        scene
    }

    fn scene_document(scene: SceneBuilder) -> EditorShell {
        let mut shell = EditorShell::new();
        shell.open_document(Box::new(SceneEditorDocument::new(scene)), None);
        shell
    }

    #[test]
    fn scene_lights_publish_markers_without_selection() {
        let mut world = World::new();
        world.insert_resource(scene_document(scene_with_lights()));
        let lines = scene_source_lines(&world);
        assert!(!lines.is_empty());
        assert_eq!(lines.len() % 2, 0, "lines are vertex endpoint pairs");
        // Each marker carries the light color in its RGB channels.
        assert!(
            lines
                .iter()
                .all(|vertex| vertex[3..].iter().all(|c| c.is_finite()))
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
