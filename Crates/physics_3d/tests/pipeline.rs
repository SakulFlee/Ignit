//! End-to-end tests for the 3D ECS ↔ Rapier bridge.

use cgmath::Point3;
use cgmath::Vector3;
use ignit_ecs::{Commands, System, World};
use ignit_ecs_bridge::{DeltaTime, Position, Rotation, TimingsHistoryConfig};
use ignit_physics::{PhysicsDiagnostics3D, PhysicsMarkerShape3D, PhysicsSourceMarkers3D};
use ignit_physics_3d::components::{Collider3D, ColliderShape3D, TeleportRequest3D};
use ignit_physics_3d::{PhysicsPose3DComponent, PhysicsSystem3D, PhysicsWorld3D, RigidBody3D};

const FRAME: f64 = 1.0 / 60.0;

fn physics_world() -> World {
    let mut world = World::new();
    world.insert_resource(PhysicsWorld3D::new());
    world.insert_resource(DeltaTime(FRAME));
    world.insert_resource(PhysicsDiagnostics3D::default());
    world.insert_resource(TimingsHistoryConfig {
        enabled: true,
        window_secs: 10.0,
    });
    world
}

fn run_frames(world: &mut World, frames: usize) {
    let mut system = PhysicsSystem3D::new();
    for _ in 0..frames {
        let mut commands = Commands::new();
        system.run(world, &mut commands);
        commands.flush(world).expect("command flush");
    }
}

#[test]
fn a_dynamic_body_falls_and_writes_back() {
    let mut world = physics_world();
    let entity = world.spawn_bundle((
        Position(Point3::new(0.0, 10.0, 0.0)),
        Rotation::identity(),
        RigidBody3D::dynamic(),
        Collider3D::new(ColliderShape3D::ball(0.5)),
    ));

    run_frames(&mut world, 90);

    let position = world
        .get_component_store::<Position>()
        .and_then(|store| store.get_component(entity.index).copied())
        .expect("position");

    assert!(position.0.y < 10.0, "body did not fall: {}", position.0.y);

    let poses = world
        .get_component_store::<PhysicsPose3DComponent>()
        .expect("pose store");
    assert!(poses.get_component(entity.index).is_some());
}

#[test]
fn diagnostics_report_body_counts_and_frame_timings() {
    let mut world = physics_world();
    world.spawn_bundle((
        Position(Point3::new(0.0, 10.0, 0.0)),
        Rotation::identity(),
        RigidBody3D::dynamic(),
        Collider3D::new(ColliderShape3D::ball(0.5)),
    ));

    run_frames(&mut world, 2);

    let diagnostics = world
        .get_resource::<PhysicsDiagnostics3D>()
        .expect("diagnostics resource");
    assert_eq!(diagnostics.body_count, 1);
    assert_eq!(diagnostics.collider_count, 1);
    assert_eq!(diagnostics.character_count, 0);
    assert_eq!(diagnostics.substeps, 1);
    assert!(diagnostics.frame_ms > 0.0);
    assert!(diagnostics.frame_ms >= diagnostics.step_ms);
    assert!(diagnostics.step_ms > 0.0);
    assert_eq!(diagnostics.writebacks + diagnostics.skipped_writebacks, 1);
    assert!(
        diagnostics.stage.total_ms() > 0.0,
        "Rapier stage timings should be populated"
    );
    assert_eq!(diagnostics.history.frame_count(), 2);
    assert_eq!(diagnostics.history.history().len(), 2);
    assert!(diagnostics.history.samples()[0].last_ms > 0.0);
}

#[test]
fn source_markers_mirror_colliders_when_requested() {
    let mut world = physics_world();
    world.spawn_bundle((
        Position(Point3::new(2.0, 3.0, 4.0)),
        Rotation::identity(),
        RigidBody3D::fixed(),
        Collider3D::new(ColliderShape3D::cuboid(Vector3::new(0.5, 1.0, 1.5))),
    ));
    run_frames(&mut world, 1);
    assert!(
        world.get_resource::<PhysicsSourceMarkers3D>().is_none(),
        "markers stay unallocated without an editor request"
    );

    world.insert_resource(PhysicsSourceMarkers3D::default());
    run_frames(&mut world, 1);
    let markers = world
        .get_resource::<PhysicsSourceMarkers3D>()
        .expect("marker resource");
    assert_eq!(markers.0.len(), 1);
    match markers.0[0].shape {
        PhysicsMarkerShape3D::Cuboid { half_extents } => {
            assert!((half_extents.x - 0.5).abs() < 1e-4);
            assert!((half_extents.y - 1.0).abs() < 1e-4);
            assert!((half_extents.z - 1.5).abs() < 1e-4);
        }
        _ => panic!("expected cuboid marker"),
    }
}

#[test]
fn despawn_releases_the_backend_body() {
    let mut world = physics_world();
    let entity = world.spawn_bundle((
        Position(Point3::new(0.0, 2.0, 0.0)),
        Rotation::identity(),
        RigidBody3D::dynamic(),
        Collider3D::new(ColliderShape3D::ball(0.5)),
    ));

    run_frames(&mut world, 2);
    assert_eq!(
        world
            .get_resource::<PhysicsWorld3D>()
            .map(|physics| physics.body_count())
            .unwrap(),
        1
    );

    world.despawn_entity(&entity);
    run_frames(&mut world, 1);
    assert_eq!(
        world
            .get_resource::<PhysicsWorld3D>()
            .map(|physics| physics.body_count())
            .unwrap(),
        0
    );
}

#[test]
fn teleport_requests_are_consumed() {
    let mut world = physics_world();
    let entity = world.spawn_bundle((
        Position(Point3::new(0.0, 0.0, 0.0)),
        Rotation::identity(),
        RigidBody3D::fixed(),
        TeleportRequest3D::from_position(Vector3::new(2.0, 3.0, 4.0)),
    ));

    run_frames(&mut world, 1);

    let still_attached = world
        .get_component_store::<TeleportRequest3D>()
        .map(|store| store.get_component(entity.index).is_some())
        .unwrap_or(false);
    assert!(!still_attached, "teleport request must be consumed");

    let pose = world
        .get_resource::<PhysicsWorld3D>()
        .and_then(|physics| physics.pose(entity))
        .expect("pose");
    assert!((pose.position.x - 2.0).abs() < 1e-3);
    assert!((pose.position.y - 3.0).abs() < 1e-3);
    assert!((pose.position.z - 4.0).abs() < 1e-3);
}
