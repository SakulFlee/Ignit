//! A headless ECS + Rapier 2D harness.
//!
//! The harness runs the real frame system without a GPU, a window, or a render
//! backend. It is the reference pattern for adapter tests: spawn ECS entities,
//! run [`PhysicsSystem2D`], and assert on ECS components and resources.

use cgmath::Vector2;
use ignit_ecs::{Commands, Entity, Events, System, World};
use ignit_ecs_bridge::{DeltaTime, Shape2D, Transform2D};
use ignit_physics::{CollisionPhase, QueryFilter};
use ignit_physics_2d::{
    Collider2D, CollisionEvent2D, ContactEvent2D, PhysicsSystem2D, PhysicsWorld2D, RigidBody2D,
};

const FRAME: f64 = 1.0 / 60.0;

struct PhysicsHarness {
    world: World,
}

impl PhysicsHarness {
    fn new() -> Self {
        let mut world = World::new();
        world.insert_resource(PhysicsWorld2D::new());
        world.insert_resource(DeltaTime(FRAME));
        world.insert_resource(Events::<CollisionEvent2D>::new());
        world.insert_resource(Events::<ContactEvent2D>::new());
        Self { world }
    }

    fn with_gravity(self, gravity: Vector2<f32>) -> Self {
        self.world
            .get_resource_mut::<PhysicsWorld2D>()
            .expect("physics resource")
            .set_gravity(gravity);
        self
    }

    fn spawn_fixed(&mut self, position: Vector2<f32>, size: Vector2<f32>) -> Entity {
        self.world.spawn_bundle((
            Transform2D::from_translation(position),
            RigidBody2D::fixed(),
            Shape2D::quad(size, [1.0; 4]),
        ))
    }

    fn spawn_dynamic(&mut self, position: Vector2<f32>, radius: f32) -> Entity {
        self.world.spawn_bundle((
            Transform2D::from_translation(position),
            RigidBody2D::dynamic(),
            Shape2D::circle(radius, [1.0; 4]),
        ))
    }

    fn run(&mut self, frames: usize) {
        let mut system = PhysicsSystem2D::new();
        for _ in 0..frames {
            let mut commands = Commands::new();
            system.run(&self.world, &mut commands);
            commands.flush(&mut self.world).expect("command flush");
        }
    }

    fn transform(&self, entity: Entity) -> Transform2D {
        self.world
            .get_component_store::<Transform2D>()
            .and_then(|store| store.get_component(entity.index).copied())
            .expect("transform")
    }

    fn collisions(&self) -> Vec<CollisionEvent2D> {
        self.world
            .get_resource::<Events<CollisionEvent2D>>()
            .expect("collision events")
            .read()
            .copied()
            .collect()
    }

    fn body_count(&self) -> usize {
        self.world
            .get_resource::<PhysicsWorld2D>()
            .expect("physics resource")
            .body_count()
    }

    fn physics_resource(&self) -> impl std::ops::Deref<Target = PhysicsWorld2D> + '_ {
        self.world
            .get_resource::<PhysicsWorld2D>()
            .expect("physics")
    }
}

#[test]
fn a_body_falls_and_stops_on_the_floor() {
    let mut harness = PhysicsHarness::new().with_gravity(Vector2::new(0.0, -10.0));
    harness.spawn_fixed(Vector2::new(0.0, -1.0), Vector2::new(20.0, 1.0));
    let ball = harness.spawn_dynamic(Vector2::new(0.0, 5.0), 0.5);

    harness.run(180);

    let y = harness.transform(ball).position.y;
    assert!((y - 0.0).abs() < 0.1, "ball did not rest on the floor: {y}");
}

#[test]
fn boxes_stack_without_sinking() {
    let mut harness = PhysicsHarness::new().with_gravity(Vector2::new(0.0, -10.0));
    harness.spawn_fixed(Vector2::new(0.0, -1.0), Vector2::new(20.0, 1.0));

    let mut boxes = Vec::new();
    for level in 0..4 {
        let y = 0.5 + level as f32 * 0.9;
        boxes.push(harness.world.spawn_bundle((
            Transform2D::from_translation(Vector2::new(0.0, y)),
            RigidBody2D::dynamic(),
            Shape2D::quad(Vector2::new(0.8, 0.8), [1.0; 4]),
        )));
    }

    harness.run(240);

    for (index, box_entity) in boxes.iter().enumerate() {
        let y = harness.transform(*box_entity).position.y;
        // Floor top is -0.5 and each box is 0.8 tall.
        let expected = -0.1 + index as f32 * 0.8;
        assert!(
            (y - expected).abs() < 0.25,
            "box {index} settled at {y}, expected about {expected}"
        );
    }
}

#[test]
fn despawning_releases_the_backend_body() {
    let mut harness = PhysicsHarness::new();
    let body = harness.spawn_dynamic(Vector2::new(0.0, 1.0), 0.5);
    harness.run(2);
    assert_eq!(harness.body_count(), 1);

    harness.world.despawn_entity(&body);
    harness.run(1);

    assert_eq!(harness.body_count(), 0);
}

#[test]
fn collision_events_are_resolved_to_entities() {
    let mut harness = PhysicsHarness::new().with_gravity(Vector2::new(0.0, -10.0));
    let floor = harness.spawn_fixed(Vector2::new(0.0, -1.0), Vector2::new(20.0, 1.0));
    let ball = harness.spawn_dynamic(Vector2::new(0.0, 3.0), 0.5);

    let mut started = false;
    for _ in 0..180 {
        harness.run(1);
        started |= harness.collisions().iter().any(|event| {
            event.phase == CollisionPhase::Started
                && event.involves(ball)
                && event.other(ball) == Some(floor)
        });
        if started {
            break;
        }
    }

    assert!(started, "the fall never produced a collision event");
}

#[test]
fn queries_name_live_entities() {
    let mut harness = PhysicsHarness::new();
    let target = harness.spawn_fixed(Vector2::new(2.0, 0.0), Vector2::new(2.0, 2.0));
    harness.run(1);

    let hits = harness
        .physics_resource()
        .intersections_with_point(cgmath::Point2::new(2.0, 0.0), &QueryFilter::new());
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].entity, target);

    let hit = harness
        .physics_resource()
        .cast_ray(
            cgmath::Point2::new(0.0, 0.0),
            Vector2::new(1.0, 0.0),
            10.0,
            &QueryFilter::new(),
        )
        .expect("ray hit");
    assert_eq!(hit.entity, target);
}

#[test]
fn a_custom_collider_can_replace_the_shape_collider() {
    let mut harness = PhysicsHarness::new();
    let entity = harness.world.spawn_bundle((
        Transform2D::from_translation(Vector2::new(0.0, 0.0)),
        RigidBody2D::fixed(),
        Shape2D::quad(Vector2::new(4.0, 4.0), [1.0; 4]),
        Collider2D::new(ignit_2d::ColliderShape::Ball { radius: 1.0 }).as_sensor(),
    ));
    harness.run(1);

    let hits = harness
        .physics_resource()
        .intersections_with_point(cgmath::Point2::new(0.5, 0.0), &QueryFilter::new());
    assert_eq!(hits.len(), 1, "the ball collider should be used");
    assert_eq!(hits[0].entity, entity);

    // The quad shape would cover this point, but the ball does not.
    let outside = harness
        .physics_resource()
        .intersections_with_point(cgmath::Point2::new(1.5, 0.0), &QueryFilter::new());
    assert!(outside.is_empty(), "the ball must not use the quad bounds");
}
