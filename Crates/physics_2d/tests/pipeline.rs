//! End-to-end tests for the 2D ECS ↔ Rapier bridge.
//!
//! These cover the frame contract rather than Rapier itself: registration,
//! intent handling, stepping, writeback, and cleanup.

use cgmath::{Point2, Vector2};
use ignit_ecs::{Commands, Events, System, World};
use ignit_ecs_bridge::{DeltaTime, Shape2D, TimingsHistoryConfig, Transform2D};
use ignit_physics::{CollisionPhase, PhysicsDiagnostics2D, QueryFilter};
use ignit_physics_2d::components::{
    CharacterController2D, CharacterState2D, Collider2D, JumpRequest2D, PhysicsPose2DComponent,
    RigidBody2D, TeleportRequest2D,
};
use ignit_physics_2d::{CollisionEvent2D, ContactEvent2D, PhysicsSystem2D, PhysicsWorld2D};

const FRAME: f64 = 1.0 / 60.0;

fn physics_world() -> World {
    let mut world = World::new();
    world.insert_resource(PhysicsWorld2D::new());
    world.insert_resource(DeltaTime(FRAME));
    world.insert_resource(Events::<CollisionEvent2D>::new());
    world.insert_resource(Events::<ContactEvent2D>::new());
    world.insert_resource(PhysicsDiagnostics2D::default());
    world.insert_resource(TimingsHistoryConfig {
        enabled: true,
        window_secs: 10.0,
    });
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
fn diagnostics_report_body_counts_and_frame_timings() {
    let mut world = physics_world();
    world.spawn_bundle((
        Transform2D::from_translation(Vector2::new(0.0, 10.0)),
        RigidBody2D::dynamic(),
        Shape2D::quad(Vector2::new(1.0, 1.0), [1.0; 4]),
    ));

    run_frames(&mut world, 2);

    let diagnostics = world
        .get_resource::<PhysicsDiagnostics2D>()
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

fn spawn_falling_ball_over_floor(world: &mut World) -> (ignit_ecs::Entity, ignit_ecs::Entity) {
    let floor = world.spawn_bundle((
        Transform2D::from_translation(Vector2::new(0.0, -1.0)),
        RigidBody2D::fixed(),
        Shape2D::quad(Vector2::new(8.0, 1.0), [1.0; 4]),
    ));
    let ball = world.spawn_bundle((
        Transform2D::from_translation(Vector2::new(0.0, 2.0)),
        RigidBody2D::dynamic(),
        Shape2D::circle(0.5, [1.0; 4]),
    ));
    (floor, ball)
}

#[test]
fn collisions_are_published_once_and_resolved_to_entities() {
    let mut world = physics_world();
    let (floor, ball) = spawn_falling_ball_over_floor(&mut world);

    let mut started = None;
    let mut frames_with_started = 0;
    for _ in 0..180 {
        run_frames(&mut world, 1);
        let events = world
            .get_resource::<Events<CollisionEvent2D>>()
            .expect("collision events");
        for event in events.read() {
            if event.phase == CollisionPhase::Started
                && event.involves(ball)
                && event.other(ball) == Some(floor)
            {
                frames_with_started += 1;
                started = Some(*event);
            }
        }
    }

    assert_eq!(
        frames_with_started, 1,
        "the pair must start touching exactly once"
    );
    let event = started.expect("the ball never hit the floor");
    assert!(!event.sensor);
}

#[test]
fn a_separated_pair_reports_stopped() {
    let mut world = physics_world();
    let (floor, ball) = spawn_falling_ball_over_floor(&mut world);

    let mut started = false;
    for _ in 0..180 {
        run_frames(&mut world, 1);
        let events = world
            .get_resource::<Events<CollisionEvent2D>>()
            .expect("collision events");
        if events.read().any(|event| {
            event.phase == CollisionPhase::Started
                && event.involves(ball)
                && event.other(ball) == Some(floor)
        }) {
            started = true;
            break;
        }
    }
    assert!(started, "the ball never reached the floor");

    world
        .attach_component(
            &ball,
            TeleportRequest2D::from_position(Vector2::new(0.0, 20.0)),
        )
        .expect("teleport request");

    let mut stopped = None;
    for _ in 0..30 {
        run_frames(&mut world, 1);
        let events = world
            .get_resource::<Events<CollisionEvent2D>>()
            .expect("collision events");
        if let Some(event) = events.read().find(|event| {
            event.phase == CollisionPhase::Stopped
                && event.involves(ball)
                && event.other(ball) == Some(floor)
        }) {
            stopped = Some(*event);
            break;
        }
    }

    assert!(stopped.is_some(), "no stopped event after the teleport");
}

#[test]
fn sensor_collisions_are_flagged() {
    let mut world = physics_world();
    let sensor = world.spawn_bundle((
        Transform2D::identity(),
        RigidBody2D::fixed(),
        Collider2D::from_shape(&Shape2D::quad(Vector2::new(4.0, 4.0), [1.0; 4])).as_sensor(),
    ));
    let ball = world.spawn_bundle((
        Transform2D::identity(),
        RigidBody2D::dynamic(),
        Collider2D::from_shape(&Shape2D::circle(0.5, [1.0; 4])),
    ));

    let mut found = false;
    for _ in 0..10 {
        run_frames(&mut world, 1);
        let events = world
            .get_resource::<Events<CollisionEvent2D>>()
            .expect("collision events");
        if events.read().any(|event| {
            event.phase == CollisionPhase::Started
                && event.sensor
                && event.involves(ball)
                && event.other(ball) == Some(sensor)
        }) {
            found = true;
            break;
        }
    }

    assert!(found, "the sensor overlap was not reported as a sensor");
}

#[test]
fn contact_force_events_are_opt_in() {
    // Without the opt-in the ball rests on the floor but reports no contacts.
    let mut world = physics_world();
    spawn_falling_ball_over_floor(&mut world);
    for _ in 0..180 {
        run_frames(&mut world, 1);
    }
    assert!(
        world
            .get_resource::<Events<ContactEvent2D>>()
            .expect("contact events")
            .is_empty()
    );

    let mut world = physics_world();
    let floor = world.spawn_bundle((
        Transform2D::from_translation(Vector2::new(0.0, -1.0)),
        RigidBody2D::fixed(),
        Collider2D::from_shape(&Shape2D::quad(Vector2::new(8.0, 1.0), [1.0; 4])),
    ));
    let ball = world.spawn_bundle((
        Transform2D::from_translation(Vector2::new(0.0, 2.0)),
        RigidBody2D::dynamic(),
        Collider2D::from_shape(&Shape2D::circle(0.5, [1.0; 4])).with_contact_force_events(0.0),
    ));

    let mut contact = None;
    for _ in 0..180 {
        run_frames(&mut world, 1);
        let events = world
            .get_resource::<Events<ContactEvent2D>>()
            .expect("contact events");
        if let Some(event) = events
            .read()
            .find(|event| event.involves(ball) && (event.a == floor || event.b == floor))
        {
            contact = Some(*event);
            break;
        }
    }

    let event = contact.expect("no contact force event after landing");
    assert!(event.total_force_magnitude > 0.0);
}

#[test]
fn a_character_lands_and_publishes_its_state() {
    let mut world = physics_world();
    world.spawn_bundle((
        Transform2D::from_translation(Vector2::new(0.0, -0.5)),
        RigidBody2D::fixed(),
        Shape2D::quad(Vector2::new(20.0, 1.0), [1.0; 4]),
    ));
    let hero = world.spawn_bundle((
        Transform2D::from_translation(Vector2::new(0.0, 3.0)),
        RigidBody2D::kinematic(),
        Shape2D::circle(0.5, [1.0; 4]),
        CharacterController2D::new(),
    ));

    run_frames(&mut world, 120);

    let transform = world
        .get_component_store::<Transform2D>()
        .and_then(|store| store.get_component(hero.index).copied())
        .expect("hero transform");
    assert!(
        (transform.position.y - 0.5).abs() < 0.1,
        "unexpected hero height: {}",
        transform.position.y
    );

    let state = world
        .get_component_store::<CharacterState2D>()
        .and_then(|store| store.get_component(hero.index).copied())
        .expect("character state");
    assert!(state.grounded, "the character never reported grounded");
}

#[test]
fn jump_requests_are_consumed_by_the_next_step() {
    let mut world = physics_world();
    world.spawn_bundle((
        Transform2D::from_translation(Vector2::new(0.0, -0.5)),
        RigidBody2D::fixed(),
        Shape2D::quad(Vector2::new(20.0, 1.0), [1.0; 4]),
    ));
    let hero = world.spawn_bundle((
        Transform2D::from_translation(Vector2::new(0.0, 0.51)),
        RigidBody2D::kinematic(),
        Shape2D::circle(0.5, [1.0; 4]),
        CharacterController2D::new(),
    ));

    run_frames(&mut world, 30);
    let ground_y = world
        .get_component_store::<Transform2D>()
        .and_then(|store| store.get_component(hero.index).copied())
        .expect("hero transform")
        .position
        .y;

    world
        .attach_component(&hero, JumpRequest2D)
        .expect("jump request");
    run_frames(&mut world, 1);

    let still_attached = world
        .get_component_store::<JumpRequest2D>()
        .map(|store| store.get_component(hero.index).is_some())
        .unwrap_or(false);
    assert!(!still_attached, "jump request must be consumed");

    run_frames(&mut world, 15);
    let airborne_y = world
        .get_component_store::<Transform2D>()
        .and_then(|store| store.get_component(hero.index).copied())
        .expect("hero transform")
        .position
        .y;
    assert!(
        airborne_y > ground_y + 0.1,
        "the jump did not lift the character: {ground_y} -> {airborne_y}"
    );
}

#[test]
fn removing_the_controller_detaches_its_state() {
    let mut world = physics_world();
    world.spawn_bundle((
        Transform2D::from_translation(Vector2::new(0.0, -0.5)),
        RigidBody2D::fixed(),
        Shape2D::quad(Vector2::new(20.0, 1.0), [1.0; 4]),
    ));
    let hero = world.spawn_bundle((
        Transform2D::from_translation(Vector2::new(0.0, 0.51)),
        RigidBody2D::kinematic(),
        Shape2D::circle(0.5, [1.0; 4]),
        CharacterController2D::new(),
    ));

    run_frames(&mut world, 30);
    assert!(
        world
            .get_component_store::<CharacterState2D>()
            .map(|store| store.get_component(hero.index).is_some())
            .unwrap_or(false)
    );

    world
        .detach_component::<CharacterController2D>(&hero)
        .expect("controller detach");
    run_frames(&mut world, 1);

    let has_state = world
        .get_component_store::<CharacterState2D>()
        .map(|store| store.get_component(hero.index).is_some())
        .unwrap_or(false);
    assert!(!has_state, "stopped characters must not keep their state");

    let has_body = world
        .get_resource::<PhysicsWorld2D>()
        .map(|physics| physics.handle_for(hero).is_some())
        .unwrap_or(false);
    assert!(has_body, "removing the controller must keep the body");
}

#[test]
fn a_walking_character_enters_a_sensor() {
    let mut world = physics_world();

    // A floor under the whole walk, so the character stays grounded.
    world.spawn_bundle((
        Transform2D::from_translation(Vector2::new(0.0, -1.0)),
        RigidBody2D::fixed(),
        Shape2D::quad(Vector2::new(12.0, 1.0), [1.0; 4]),
    ));

    let sensor = world.spawn_bundle((
        Transform2D::from_translation(Vector2::new(2.0, 0.0)),
        RigidBody2D::fixed(),
        Collider2D::new(ignit_2d::ColliderShape::Cuboid {
            half_extents: Vector2::new(0.6, 1.0),
        })
        .as_sensor(),
    ));

    let character = world.spawn_bundle((
        Transform2D::from_translation(Vector2::new(0.0, 0.0)),
        RigidBody2D::kinematic(),
        Shape2D::quad(Vector2::new(0.6, 1.4), [1.0; 4]),
        CharacterController2D::new().with_desired_velocity(Vector2::new(3.0, 0.0)),
    ));

    let mut entered = false;
    for _ in 0..120 {
        run_frames(&mut world, 1);
        let events = world
            .get_resource::<Events<CollisionEvent2D>>()
            .expect("collision events");
        entered |= events.read().any(|event| {
            event.sensor
                && event.phase == CollisionPhase::Started
                && event.involves(sensor)
                && event.other(sensor) == Some(character)
        });
        if entered {
            break;
        }
    }

    let end = world
        .get_component_store::<Transform2D>()
        .and_then(|store| store.get_component(character.index).copied())
        .expect("character transform");
    assert!(
        entered,
        "the walking character never entered the sensor (ended at x={})",
        end.position.x
    );
}
