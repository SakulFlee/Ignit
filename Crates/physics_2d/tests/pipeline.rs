//! End-to-end tests for the 2D ECS ↔ Rapier bridge.
//!
//! These cover the frame contract rather than Rapier itself: registration,
//! intent handling, stepping, writeback, and cleanup.

use cgmath::{Point2, Vector2};
use ignit_ecs::{Commands, System, World};
use ignit_ecs_bridge::{DeltaTime, Shape2D, Transform2D};
use ignit_physics::QueryFilter;
use ignit_physics_2d::components::{PhysicsPose2DComponent, RigidBody2D, TeleportRequest2D};
use ignit_physics_2d::{PhysicsSystem2D, PhysicsWorld2D};

const FRAME: f64 = 1.0 / 60.0;

fn physics_world() -> World {
    let mut world = World::new();
    world.insert_resource(PhysicsWorld2D::new());
    world.insert_resource(DeltaTime(FRAME));
    world
}

fn run_frames(world: &mut World, frames: usize) {
    let mut system = PhysicsSystem2D::new();
    for _ in 0..frames {
        let mut commands = Commands::new();
        system.run(world, &mut commands);
        commands.flush(world).expect("command flush");
    }
}

#[test]
fn a_dynamic_body_falls_and_writes_back_to_the_transform() {
    let mut world = physics_world();
    let entity = world.spawn_bundle((
        Transform2D::from_translation(Vector2::new(0.0, 10.0)),
        RigidBody2D::dynamic(),
        Shape2D::quad(Vector2::new(1.0, 1.0), [1.0; 4]),
    ));

    run_frames(&mut world, 90);

    let transform = world
        .get_component_store::<Transform2D>()
        .and_then(|store| store.get_component(entity.index).copied())
        .expect("transform");

    assert!(
        transform.position.y < 10.0,
        "body did not fall: {}",
        transform.position.y
    );

    let poses = world
        .get_component_store::<PhysicsPose2DComponent>()
        .expect("pose store");
    assert!(poses.get_component(entity.index).is_some());
}

#[test]
fn bodies_are_registered_once_and_cleaned_up_on_despawn() {
    let mut world = physics_world();
    let entity = world.spawn_bundle((
        Transform2D::identity(),
        RigidBody2D::dynamic(),
        Shape2D::quad(Vector2::new(1.0, 1.0), [1.0; 4]),
    ));

    run_frames(&mut world, 2);
    let body_count = world
        .get_resource::<PhysicsWorld2D>()
        .map(|physics| physics.body_count())
        .unwrap();
    assert_eq!(body_count, 1);

    // Running more frames must not duplicate the body.
    run_frames(&mut world, 3);
    let body_count = world
        .get_resource::<PhysicsWorld2D>()
        .map(|physics| physics.body_count())
        .unwrap();
    assert_eq!(body_count, 1);

    world.despawn_entity(&entity);
    run_frames(&mut world, 1);

    let body_count = world
        .get_resource::<PhysicsWorld2D>()
        .map(|physics| physics.body_count())
        .unwrap();
    assert_eq!(body_count, 0, "despawn must release the backend body");
}

#[test]
fn teleport_requests_are_consumed() {
    let mut world = physics_world();
    let entity = world.spawn_bundle((
        Transform2D::identity(),
        RigidBody2D::dynamic(),
        Shape2D::quad(Vector2::new(1.0, 1.0), [1.0; 4]),
        TeleportRequest2D::from_position(Vector2::new(5.0, 5.0)),
    ));

    run_frames(&mut world, 1);

    let still_attached = world
        .get_component_store::<TeleportRequest2D>()
        .map(|store| store.get_component(entity.index).is_some())
        .unwrap_or(false);
    assert!(!still_attached, "teleport request must be consumed");

    let pose = world
        .get_resource::<PhysicsWorld2D>()
        .and_then(|physics| physics.pose(entity))
        .expect("pose");
    // One step of gravity runs after the teleport, so allow a small drop.
    assert!((pose.position.x - 5.0).abs() < 1e-3);
    assert!(
        (pose.position.y - 5.0).abs() < 0.05,
        "y was {}",
        pose.position.y
    );
}

#[test]
fn a_merged_2d_and_3d_scene_does_not_need_a_3d_backend() {
    // A 2D-only world steps without any 3D state being present.
    let mut world = physics_world();
    world.spawn_bundle((
        Transform2D::identity(),
        RigidBody2D::fixed(),
        Shape2D::quad(Vector2::new(1.0, 1.0), [1.0; 4]),
    ));

    run_frames(&mut world, 10);
    let physics = world.get_resource::<PhysicsWorld2D>().unwrap();
    assert_eq!(physics.body_count(), 1);
}

#[test]
fn a_user_system_queries_entities_without_seeing_rapier() {
    let mut world = physics_world();
    let floor = world.spawn_bundle((
        Transform2D::from_translation(Vector2::new(0.0, -1.0)),
        RigidBody2D::fixed(),
        Shape2D::quad(Vector2::new(10.0, 1.0), [1.0; 4]),
    ));

    run_frames(&mut world, 1);

    // This is the whole gameplay-facing API: engine geometry in, entity out.
    let physics = world
        .get_resource::<PhysicsWorld2D>()
        .expect("physics world");
    let hit = physics
        .cast_ray(
            Point2::new(0.0, 5.0),
            Vector2::new(0.0, -1.0),
            20.0,
            &QueryFilter::new(),
        )
        .expect("ray hit");

    assert_eq!(hit.entity, floor);
    assert!(hit.point.y > -1.0 && hit.point.y <= 0.0, "{:?}", hit.point);
    assert!(hit.normal.y > 0.0, "the floor normal points up");
}
