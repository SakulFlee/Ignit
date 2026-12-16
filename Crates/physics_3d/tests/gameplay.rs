//! End-to-end 3D gameplay tests: events, queries, characters, and instances.

use cgmath::{Point3, Quaternion, Vector3};
use ignit_ecs::{Commands, Events, System, World};
use ignit_ecs_bridge::{
    DeltaTime, ModelDirty, ModelInstanceSelector3D, ModelInstances, Position, Rotation,
};
use ignit_math::Transform;
use ignit_physics::{CollisionPhase, QueryFilter};
use ignit_physics_3d::components::{CharacterController3D, CharacterState3D, JumpRequest3D};
use ignit_physics_3d::{
    Collider3D, ColliderShape3D, CollisionEvent3D, ContactEvent3D, PhysicsSystem3D, PhysicsWorld3D,
    RigidBody3D,
};

const FRAME: f64 = 1.0 / 60.0;

fn world() -> World {
    let mut world = World::new();
    world.insert_resource(PhysicsWorld3D::new());
    world.insert_resource(DeltaTime(FRAME));
    world.insert_resource(Events::<CollisionEvent3D>::new());
    world.insert_resource(Events::<ContactEvent3D>::new());
    world
}

fn run(world: &mut World, frames: usize) {
    let mut system = PhysicsSystem3D::new();
    for _ in 0..frames {
        let mut commands = Commands::new();
        system.run(world, &mut commands);
        commands.flush(world).expect("command flush");
    }
}

fn position(world: &World, entity: ignit_ecs::Entity) -> Point3<f32> {
    let store = world.get_component_store::<Position>();
    store
        .as_ref()
        .and_then(|store| store.get_component(entity.index))
        .map(|position| position.0)
        .expect("position")
}

fn floor(world: &mut World) {
    world.spawn_bundle((
        Position(Point3::new(0.0, -0.5, 0.0)),
        Rotation(Quaternion::new(1.0, 0.0, 0.0, 0.0)),
        RigidBody3D::fixed(),
        Collider3D::new(ColliderShape3D::cuboid(Vector3::new(10.0, 0.5, 10.0))),
    ));
}

#[test]
fn collisions_and_queries_return_entities() {
    let mut world = world();
    floor(&mut world);
    let ball = world.spawn_bundle((
        Position(Point3::new(0.0, 4.0, 0.0)),
        Rotation(Quaternion::new(1.0, 0.0, 0.0, 0.0)),
        RigidBody3D::dynamic(),
        Collider3D::new(ColliderShape3D::ball(0.5)).with_restitution(0.4),
    ));

    let mut hit_floor = false;
    for _ in 0..180 {
        run(&mut world, 1);
        let events = world
            .get_resource::<Events<CollisionEvent3D>>()
            .expect("events");
        hit_floor |= events
            .read()
            .any(|event| event.phase == CollisionPhase::Started && event.involves(ball));
        if hit_floor {
            break;
        }
    }
    assert!(hit_floor, "the ball never reported a collision");

    let physics = world.get_resource::<PhysicsWorld3D>().expect("physics");
    let hits = physics.intersections_with_point(Point3::new(0.0, -0.5, 0.0), &QueryFilter::new());
    assert!(!hits.is_empty(), "the floor was not found by a point query");

    let ray = physics
        .cast_ray(
            Point3::new(0.0, 5.0, 0.0),
            Vector3::new(0.0, -1.0, 0.0),
            20.0,
            &QueryFilter::new(),
        )
        .expect("ray hit");
    assert!(ray.point.y > 0.5, "ray hit the wrong object: {ray:?}");
}

#[test]
fn contact_force_events_are_opt_in() {
    let mut world = world();
    floor(&mut world);
    world.spawn_bundle((
        Position(Point3::new(0.0, 2.0, 0.0)),
        Rotation(Quaternion::new(1.0, 0.0, 0.0, 0.0)),
        RigidBody3D::dynamic(),
        Collider3D::new(ColliderShape3D::ball(0.5)).with_contact_force_events(0.0),
    ));

    let mut contact = false;
    for _ in 0..180 {
        run(&mut world, 1);
        contact |= !world
            .get_resource::<Events<ContactEvent3D>>()
            .expect("contacts")
            .is_empty();
        if contact {
            break;
        }
    }
    assert!(contact, "the opted-in contact force was not reported");
}

#[test]
fn a_character_walks_and_jumps() {
    let mut world = world();
    floor(&mut world);
    let character = world.spawn_bundle((
        Position(Point3::new(0.0, 1.0, 0.0)),
        Rotation(Quaternion::new(1.0, 0.0, 0.0, 0.0)),
        RigidBody3D::kinematic(),
        Collider3D::new(ColliderShape3D::capsule(0.5, 0.3)),
        CharacterController3D::new()
            .with_desired_velocity(Vector3::new(2.0, 0.0, 0.0))
            .with_jump_speed(6.0),
    ));

    run(&mut world, 30);

    let y = position(&world, character).y;
    assert!(y > -1.0, "character fell through the floor: {y}");

    let grounded = {
        let states = world.get_component_store::<CharacterState3D>();
        states
            .as_ref()
            .and_then(|store| store.get_component(character.index))
            .is_some_and(|state| state.grounded)
    };
    assert!(grounded, "character never grounded");

    let x_before = position(&world, character).x;

    let mut commands = Commands::new();
    commands.attach_component(&character, JumpRequest3D);
    commands.flush(&mut world).expect("jump request");
    run(&mut world, 20);

    let position = position(&world, character);
    assert!(position.x > x_before + 0.2, "the character did not walk");
    assert!(position.y > 0.0, "the jump did not lift the character");
}

#[test]
fn a_character_pushes_dynamic_boxes() {
    let mut world = world();
    floor(&mut world);
    let _character = world.spawn_bundle((
        Position(Point3::new(0.0, 1.0, 0.0)),
        Rotation(Quaternion::new(1.0, 0.0, 0.0, 0.0)),
        RigidBody3D::kinematic(),
        Collider3D::new(ColliderShape3D::capsule(0.5, 0.3)),
        CharacterController3D::new().with_desired_velocity(Vector3::new(2.0, 0.0, 0.0)),
    ));
    let box_entity = world.spawn_bundle((
        Position(Point3::new(1.3, 0.5, 0.0)),
        Rotation(Quaternion::new(1.0, 0.0, 0.0, 0.0)),
        RigidBody3D::dynamic(),
        Collider3D::new(ColliderShape3D::cuboid(Vector3::new(0.5, 0.5, 0.5))),
    ));

    let start_x = position(&world, box_entity).x;
    run(&mut world, 90);
    let end_x = position(&world, box_entity).x;
    assert!(
        end_x > start_x + 0.2,
        "the character did not push the dynamic box: {start_x} -> {end_x}"
    );
}

#[test]
fn the_selected_model_instance_follows_physics() {
    let mut world = world();
    floor(&mut world);

    let mut instances = ModelInstances::new();
    let selected = instances.add_instance(Transform::new(
        Vector3::new(0.0, 3.0, 0.0),
        Quaternion::new(1.0, 0.0, 0.0, 0.0),
        Vector3::new(1.0, 1.0, 1.0),
    ));
    let other = instances.add_instance(Transform::new(
        Vector3::new(5.0, 0.0, 0.0),
        Quaternion::new(1.0, 0.0, 0.0, 0.0),
        Vector3::new(1.0, 1.0, 1.0),
    ));

    let entity = world.spawn_bundle((
        Position(Point3::new(0.0, 3.0, 0.0)),
        Rotation(Quaternion::new(1.0, 0.0, 0.0, 0.0)),
        RigidBody3D::dynamic(),
        Collider3D::new(ColliderShape3D::ball(0.5)),
        instances,
        ModelInstanceSelector3D::new(selected),
        ModelDirty(true),
    ));

    run(&mut world, 120);

    let store = world
        .get_component_store::<ModelInstances>()
        .expect("instances");
    let instances = store.get_component(entity.index).expect("instances");
    let selected_transform = instances.0.get(&selected).expect("selected instance");
    let other_transform = instances.0.get(&other).expect("other instance");

    assert!(
        selected_transform.position.y < 2.0,
        "the selected instance did not follow physics: {:?}",
        selected_transform.position
    );
    assert_eq!(
        other_transform.position,
        Vector3::new(5.0, 0.0, 0.0),
        "unselected instances must keep their authored transform"
    );
    let dirty = {
        let store = world.get_component_store::<ModelDirty>();
        store
            .as_ref()
            .and_then(|store| store.get_component(entity.index))
            .is_some_and(|dirty| dirty.0)
    };
    assert!(dirty, "the model was not marked dirty");
}
