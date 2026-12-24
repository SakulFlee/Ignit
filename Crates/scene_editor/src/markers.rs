//! Always-on viewport markers for scene lights, trigger volumes, and audio
//! components.
//!
//! Lights and audio components become small icon billboards, while sensor
//! colliders become thin trigger-volume outlines. The scene editor renders
//! them through its own overlay so they stay visible without enabling the
//! separate debug render overlay.

use cgmath::{Point3, Quaternion, Vector3};
use ignit_audio::{AudioListener, AudioSource, AudioZone, AudioZoneShape, AudioZoneTrigger};
use ignit_ecs::World;
use ignit_ecs_bridge::{LightDescriptor, Position, Rotation};
use ignit_editor::EditorShell;
use ignit_light::LightType;
use ignit_physics::{PhysicsMarkerShape3D, PhysicsSourceMarkers3D};
use ignit_procgeo::scene::{SceneBuilder, SceneCollider, ScenePhysics, SceneShape, TransformDef};

use crate::document::SceneEditorDocument;

/// Maximum number of thin trigger-volume line segments published per frame.
const MAX_SOURCE_SEGMENTS: usize = 2048;
const RING_SEGMENTS: usize = 12;

const LIGHT_FALLBACK: [f32; 3] = [1.0, 0.95, 0.75];
const TRIGGER_COLOR: [f32; 3] = [0.86, 0.44, 0.94];
const AUDIO_TRIGGER_COLOR: [f32; 3] = [0.30, 0.82, 0.98];
const AUDIO_SOURCE_COLOR: [f32; 3] = [0.30, 0.82, 0.98];
const AUDIO_LISTENER_COLOR: [f32; 3] = [1.0, 0.82, 0.35];

/// Kind of icon billboard published for a scene source.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SceneMarkerKind {
    /// Omnidirectional point light.
    LightPoint,
    /// Directional light.
    LightDirectional,
    /// Cone-shaped spot light.
    LightSpot,
    /// Positional audio source.
    AudioSource,
    /// Enabled audio listener.
    AudioListener,
}

impl SceneMarkerKind {
    /// Numeric kind passed to the marker overlay shader.
    pub(crate) fn code(self) -> f32 {
        match self {
            Self::LightPoint => 0.0,
            Self::LightDirectional => 1.0,
            Self::LightSpot => 2.0,
            Self::AudioSource => 3.0,
            Self::AudioListener => 4.0,
        }
    }
}

/// One camera-facing icon billboard published by the scene viewport.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct SceneSourceMarker {
    /// World-space anchor of the icon.
    pub position: [f32; 3],
    /// Display color of the icon.
    pub color: [f32; 3],
    /// Icon symbol to draw.
    pub kind: SceneMarkerKind,
}

/// Source marker geometry published for the current editor frame.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct SceneSourceOverlay {
    /// Thin trigger-volume outlines.
    pub lines: Vec<[f32; 6]>,
    /// Camera-facing icon billboards.
    pub markers: Vec<SceneSourceMarker>,
}

/// Ensures the optional physics marker resource is installed.
pub(crate) fn ensure_source_marker_resources(world: &mut World) {
    if world.get_resource::<PhysicsSourceMarkers3D>().is_none() {
        world.insert_resource(PhysicsSourceMarkers3D::default());
    }
}

/// Builds the current light, audio, and trigger-volume overlay data.
pub(crate) fn compute_source_overlay(world: &World) -> SceneSourceOverlay {
    let mut overlay = SceneSourceOverlay::default();
    if let Some(shell) = world.get_resource::<EditorShell>()
        && let Some(document) = shell.active_document()
        && let Some(document) = document.as_any().downcast_ref::<SceneEditorDocument>()
    {
        append_scene_trigger_lines(document.scene(), &mut overlay.lines);
    }
    append_live_trigger_lines(world, &mut overlay.lines);
    append_audio_trigger_lines(world, &mut overlay.lines);
    append_light_markers(world, &mut overlay.markers);
    append_audio_markers(world, &mut overlay.markers);
    overlay
}

/// Publishes the current source overlay into the editor overlay resource.
pub(crate) fn publish_source_overlay(world: &mut World) {
    let overlay = compute_source_overlay(world);
    set_source_overlay(world, overlay);
}

/// Clears the published source overlay when the editor hides.
pub(crate) fn clear_source_overlay(world: &mut World) {
    set_source_overlay(world, SceneSourceOverlay::default());
}

fn set_source_overlay(world: &mut World, overlay: SceneSourceOverlay) {
    if let Some(mut resource) = world.get_resource_mut::<SceneSourceOverlay>() {
        *resource = overlay;
    } else {
        world.insert_resource(overlay);
    }
}

fn push_line(lines: &mut Vec<[f32; 6]>, start: Point3<f32>, end: Point3<f32>, color: [f32; 3]) {
    if lines.len() / 2 >= MAX_SOURCE_SEGMENTS {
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

fn append_light_markers(world: &World, markers: &mut Vec<SceneSourceMarker>) {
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
        let kind = match descriptor.light_type {
            LightType::Point { .. } => SceneMarkerKind::LightPoint,
            LightType::Directional { .. } => SceneMarkerKind::LightDirectional,
            LightType::Spot { .. } => SceneMarkerKind::LightSpot,
        };
        markers.push(SceneSourceMarker {
            position: [position.0.x, position.0.y, position.0.z],
            color: visible_light_color([
                descriptor.color.x,
                descriptor.color.y,
                descriptor.color.z,
            ]),
            kind,
        });
    }
}

fn append_audio_markers(world: &World, markers: &mut Vec<SceneSourceMarker>) {
    let sources = world.get_component_store::<AudioSource>();
    let listeners = world.get_component_store::<AudioListener>();
    if sources.is_none() && listeners.is_none() {
        return;
    }
    let Some(positions) = world.get_component_store::<Position>() else {
        return;
    };
    for entity in world.entities() {
        let Some(position) = positions.get_component(entity.index) else {
            continue;
        };
        let position = [position.0.x, position.0.y, position.0.z];
        if sources
            .as_ref()
            .is_some_and(|store| store.get_component(entity.index).is_some())
        {
            markers.push(SceneSourceMarker {
                position,
                color: AUDIO_SOURCE_COLOR,
                kind: SceneMarkerKind::AudioSource,
            });
        }
        if listeners.as_ref().is_some_and(|store| {
            store
                .get_component(entity.index)
                .is_some_and(|listener| listener.enabled)
        }) {
            markers.push(SceneSourceMarker {
                position,
                color: AUDIO_LISTENER_COLOR,
                kind: SceneMarkerKind::AudioListener,
            });
        }
    }
}

fn append_scene_trigger_lines(scene: &SceneBuilder, lines: &mut Vec<[f32; 6]>) {
    for entity in &scene.entities {
        let Some(physics) = &entity.physics else {
            continue;
        };
        if !physics.sensor {
            continue;
        }
        append_declared_trigger(&entity.shape, &entity.transform, physics, lines);
    }
}

fn append_declared_trigger(
    shape: &SceneShape,
    transform: &TransformDef,
    physics: &ScenePhysics,
    lines: &mut Vec<[f32; 6]>,
) {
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
            let half = shape_half_extents(shape);
            push_oriented_box(lines, center, [ax, ay, az], half, TRIGGER_COLOR);
        }
        SceneCollider::Cuboid { half_extents } => {
            push_oriented_box(lines, center, [ax, ay, az], half_extents, TRIGGER_COLOR);
        }
        SceneCollider::Ball { radius } => {
            push_ball(lines, center, [ax, ay, az], radius, TRIGGER_COLOR);
        }
        SceneCollider::Capsule {
            half_height,
            radius,
        } => {
            push_capsule(
                lines,
                center,
                [ax, ay, az],
                half_height,
                radius,
                TRIGGER_COLOR,
            );
        }
    }
}

fn append_live_trigger_lines(world: &World, lines: &mut Vec<[f32; 6]>) {
    let Some(markers) = world.get_resource::<PhysicsSourceMarkers3D>() else {
        return;
    };
    for marker in &markers.0 {
        if !marker.sensor {
            continue;
        }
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
                    TRIGGER_COLOR,
                );
            }
            PhysicsMarkerShape3D::Ball { radius } => {
                push_ball(lines, center, [ax, ay, az], *radius, TRIGGER_COLOR);
            }
            PhysicsMarkerShape3D::Capsule {
                half_height,
                radius,
            } => {
                push_capsule(
                    lines,
                    center,
                    [ax, ay, az],
                    *half_height,
                    *radius,
                    TRIGGER_COLOR,
                );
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
                    TRIGGER_COLOR,
                );
            }
        }
    }
}

fn append_audio_trigger_lines(world: &World, lines: &mut Vec<[f32; 6]>) {
    let Some(zones) = world.get_component_store::<AudioZone>() else {
        return;
    };
    let Some(triggers) = world.get_component_store::<AudioZoneTrigger>() else {
        return;
    };
    let Some(positions) = world.get_component_store::<Position>() else {
        return;
    };
    let rotations = world.get_component_store::<Rotation>();
    for entity in world.entities() {
        let Some(zone) = zones.get_component(entity.index) else {
            continue;
        };
        if !zone.enabled || triggers.get_component(entity.index).is_none() {
            continue;
        }
        let Some(center) = positions
            .get_component(entity.index)
            .map(|position| position.0)
        else {
            continue;
        };
        let rotation = rotations
            .as_ref()
            .and_then(|store| store.get_component(entity.index))
            .map_or(Quaternion::new(1.0, 0.0, 0.0, 0.0), |rotation| rotation.0);
        match zone.shape {
            AudioZoneShape::Sphere { radius } => {
                push_ball(
                    lines,
                    center,
                    [Vector3::unit_x(), Vector3::unit_y(), Vector3::unit_z()],
                    radius,
                    AUDIO_TRIGGER_COLOR,
                );
            }
            AudioZoneShape::Box { half_extents } => {
                let ax = rotation * Vector3::unit_x();
                let ay = rotation * Vector3::unit_y();
                let az = rotation * Vector3::unit_z();
                push_oriented_box(
                    lines,
                    center,
                    [ax, ay, az],
                    [half_extents.x, half_extents.y, half_extents.z],
                    AUDIO_TRIGGER_COLOR,
                );
            }
        }
    }
}

fn push_ball(
    lines: &mut Vec<[f32; 6]>,
    center: Point3<f32>,
    axes: [Vector3<f32>; 3],
    radius: f32,
    color: [f32; 3],
) {
    let radius = radius.max(0.05);
    let [ax, ay, az] = axes;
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

fn push_capsule(
    lines: &mut Vec<[f32; 6]>,
    center: Point3<f32>,
    axes: [Vector3<f32>; 3],
    half_height: f32,
    radius: f32,
    color: [f32; 3],
) {
    let radius = radius.max(0.05);
    let half_height = half_height.max(0.0);
    let [ax, ay, az] = axes;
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

pub(crate) fn shape_half_extents(shape: &SceneShape) -> [f32; 3] {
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

#[cfg(test)]
mod tests {
    use super::*;
    use ignit_physics::{PhysicsMarker3D, PhysicsPose3D};
    use ignit_procgeo::scene::{EntityDescriptor, SceneMaterial};

    fn scene_document(scene: SceneBuilder) -> EditorShell {
        let mut shell = EditorShell::new();
        shell.open_document(Box::new(SceneEditorDocument::new(scene)), None);
        shell
    }

    fn live_marker(sensor: bool, position: Point3<f32>) -> PhysicsMarker3D {
        PhysicsMarker3D {
            pose: PhysicsPose3D::new(position, Quaternion::new(1.0, 0.0, 0.0, 0.0)),
            shape: PhysicsMarkerShape3D::Cuboid {
                half_extents: Vector3::new(0.5, 0.5, 0.5),
            },
            kind: ignit_physics::BodyKind::Static,
            sensor,
            sleeping: false,
        }
    }

    #[test]
    fn ecs_lights_publish_type_markers_without_selection() {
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
        let overlay = compute_source_overlay(&world);
        assert!(overlay.lines.is_empty());
        assert_eq!(overlay.markers.len(), 3);
        assert!(overlay.markers.iter().any(|marker| {
            marker.kind == SceneMarkerKind::LightPoint && (marker.position[0] - 1.0).abs() < 1.0e-5
        }));
        assert!(
            overlay
                .markers
                .iter()
                .any(|marker| marker.kind == SceneMarkerKind::LightDirectional)
        );
        assert!(
            overlay
                .markers
                .iter()
                .any(|marker| marker.kind == SceneMarkerKind::LightSpot)
        );
        assert!(overlay.markers.iter().all(|marker| {
            marker.position.iter().all(|c| c.is_finite())
                && marker.color.iter().all(|c| c.is_finite())
        }));
    }

    #[test]
    fn live_physics_markers_only_draw_trigger_volumes() {
        let mut world = World::new();
        world.insert_resource(PhysicsSourceMarkers3D(vec![live_marker(
            false,
            Point3::new(0.0, 0.0, 0.0),
        )]));
        let overlay = compute_source_overlay(&world);
        assert!(
            overlay.lines.is_empty(),
            "non-sensor colliders are left to the debug overlay"
        );

        world.insert_resource(PhysicsSourceMarkers3D(vec![
            live_marker(false, Point3::new(0.0, 0.0, 0.0)),
            live_marker(true, Point3::new(1.0, 2.0, 3.0)),
        ]));
        let overlay = compute_source_overlay(&world);
        assert!(!overlay.lines.is_empty());
        assert_eq!(overlay.lines.len() % 2, 0);
        assert!(
            overlay
                .lines
                .iter()
                .all(|vertex| (vertex[3] - TRIGGER_COLOR[0]).abs() < 1.0e-5),
            "live trigger volumes use the trigger color"
        );
    }

    fn declared_scene(sensor: bool) -> SceneBuilder {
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
            id: Some(if sensor { "trigger" } else { "crate" }.into()),
            label: Some("Entity".into()),
            shape: SceneShape::Box {
                size: [1.0, 1.0, 1.0],
            },
            material: "m".into(),
            transform: TransformDef::default(),
            material_override: None,
            physics: Some(ScenePhysics {
                motion: ignit_procgeo::scene::SceneMotion::Dynamic,
                collider: SceneCollider::Cuboid {
                    half_extents: [0.5, 0.5, 0.5],
                },
                sensor,
                ..Default::default()
            }),
        });
        scene
    }

    #[test]
    fn physics_declarations_only_draw_trigger_volumes() {
        let mut world = World::new();
        world.insert_resource(scene_document(declared_scene(false)));
        assert!(compute_source_overlay(&world).lines.is_empty());

        let mut world = World::new();
        world.insert_resource(scene_document(declared_scene(true)));
        let overlay = compute_source_overlay(&world);
        assert!(!overlay.lines.is_empty());
        assert_eq!(overlay.lines.len() % 2, 0);
        assert!(
            overlay
                .lines
                .iter()
                .all(|vertex| (vertex[3] - TRIGGER_COLOR[0]).abs() < 1.0e-5)
        );
    }

    #[test]
    fn audio_zone_triggers_publish_trigger_volume_outlines() {
        let mut world = World::new();
        world.spawn_bundle((
            Position::new(30.0, 5.0, 0.0),
            AudioZone::new(AudioZoneShape::Box {
                half_extents: Vector3::new(5.0, 5.0, 5.0),
            }),
            AudioZoneTrigger::new("Audio/room_enter.wav"),
        ));
        world.spawn_bundle((
            Position::new(0.0, 0.0, 0.0),
            AudioZone::new(AudioZoneShape::Sphere { radius: 3.0 }),
        ));
        let overlay = compute_source_overlay(&world);
        assert_eq!(
            overlay.lines.len(),
            24,
            "only the triggered box zone is outlined"
        );
        assert!(
            overlay
                .lines
                .iter()
                .all(|vertex| (vertex[3] - AUDIO_TRIGGER_COLOR[0]).abs() < 1.0e-5),
            "triggered audio zones use the audio trigger color"
        );
        assert!(
            overlay.lines[0][3].is_finite(),
            "zone outlines publish finite vertices"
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
        let overlay = compute_source_overlay(&world);
        assert!(overlay.lines.is_empty());
        assert_eq!(overlay.markers.len(), 2);
        assert!(overlay.markers.iter().any(|marker| {
            marker.kind == SceneMarkerKind::AudioSource
                && (marker.color[0] - AUDIO_SOURCE_COLOR[0]).abs() < 1.0e-5
        }));
        assert!(overlay.markers.iter().any(|marker| {
            marker.kind == SceneMarkerKind::AudioListener
                && (marker.color[0] - AUDIO_LISTENER_COLOR[0]).abs() < 1.0e-5
        }));
    }
}
