# Add physics to an object

A physics object is an entity with a visual description and physics
components. The physics module simulates it and writes the resulting pose; the
scene module draws that pose.

Physics is opt-in. Enable `physics2d`, `physics3d`, or both on the `ignit`
facade, and register the matching module before gameplay.

## 2D: shape, body, and collider

In 2D a `Shape2D` is both the visual and the source of a collider when no
explicit collider is attached. A dynamic body needs a `RigidBody2D`:

```rust
# extern crate ignit;
use ignit::app::{App, Module, Scene2DModule};
use ignit::cgmath::Vector2;
use ignit::ecs::{System, World};
use ignit::ecs_bridge::{Shape2D, Transform2D};
use ignit::physics_2d::{Collider2D, PhysicsModule2D, RigidBody2D};
use ignit::twod::ColliderShape;
use ignit::wgpu::{Device, Queue};

struct GameModule;

impl Module for GameModule {
    fn setup(
        &self,
        ecs: &mut World,
        _device: &Device,
        _queue: &Queue,
    ) -> Vec<Box<dyn System>> {
        // Fixed floor. Its collider is derived from the shape.
        ecs.spawn_bundle((
            Transform2D::from_translation(Vector2::new(0.0, -4.0)),
            Shape2D::quad(Vector2::new(14.0, 1.0), [0.2, 0.22, 0.26, 1.0]),
            RigidBody2D::fixed(),
        ));

        // Dynamic ball with an explicit collider for friction and restitution.
        ecs.spawn_bundle((
            Transform2D::from_translation(Vector2::new(0.0, 3.0)),
            Shape2D::circle(0.5, [0.9, 0.4, 0.2, 1.0]),
            RigidBody2D::dynamic(),
            Collider2D::new(ColliderShape::Ball { radius: 0.5 })
                .with_friction(0.6)
                .with_restitution(0.2),
        ));

        vec![]
    }
}

fn build_app() -> App {
    App::new()
        .add_module(PhysicsModule2D::new())
        .add_module(Scene2DModule::new())
        .add_module(GameModule)
}
```

`PhysicsModule2D` installs the simulation and its frame system.
`Scene2DModule` draws `Shape2D` using `Transform2D`. The physics pass writes the
interpolated pose into `Transform2D`; the scene module then draws it.

Units are metres and +Y is up, even though UI is +Y down. `pixels_per_meter` is
available when gameplay thinks in pixels.

## Move a dynamic body through intent

Gameplay does not write a dynamic body's `Transform2D`. Physics owns that
value. Write movement intent instead. This system stores the body handle
created in setup and queues a velocity change:

```rust
# extern crate ignit;
use ignit::cgmath::Vector2;
use ignit::ecs::{Commands, ComponentAccess, Entity, System, World};
use ignit::physics_2d::Velocity2D;

struct Launch {
    body: Entity,
    access: ComponentAccess,
}

impl Launch {
    fn new(body: Entity) -> Self {
        Self {
            body,
            access: ComponentAccess::new().writes::<Velocity2D>(),
        }
    }
}

impl System for Launch {
    fn name(&self) -> &str {
        "launch"
    }

    fn access(&self) -> &ComponentAccess {
        &self.access
    }

    fn run(&mut self, _world: &World, commands: &mut Commands) {
        commands.attach_component(
            &self.body,
            Velocity2D::new(Vector2::new(4.0, 0.0), 0.0),
        );
    }
}
```

Use `Velocity2D` for continuous motion, `TeleportRequest2D` for an exact
placement, and `CharacterController2D` for a kinematic character. Teleport and
jump requests are consumed by the physics pass; writing a request once does not
make it repeat. Write a velocity when intent changes rather than reattaching
the same value every tick. `minimal-2d` in the repository is the complete
working 2D reference.

## 3D models and bodies

In 3D the visual is a model entity. Physics works on that same entity: attach a
body and collider to the existing rendered object rather than creating a second
physics-only object or copying transforms yourself.

```rust
# extern crate ignit;
use ignit::cgmath::{Point3, Vector3};
use ignit::ecs::{Entity, World};
use ignit::ecs_bridge::{Position, Rotation};
use ignit::physics_3d::{Collider3D, ColliderShape3D, RigidBody3D};

fn add_physics(ecs: &mut World, model: Entity) {
    ecs.attach_bundle(
        &model,
        (
            Position(Point3::new(0.0, 2.0, 0.0)),
            Rotation::identity(),
            RigidBody3D::dynamic(),
            Collider3D::new(ColliderShape3D::cuboid(Vector3::new(0.5, 0.5, 0.5)))
                .with_friction(0.8),
        ),
    )
    .expect("model entity is alive");
}
```

Give the body the pose it should start from; physics writes the simulated pose
back to the rendered model when it changes. For movement, use `Velocity3D`,
`TeleportRequest3D`, `KinematicTarget3D`, or `CharacterController3D` rather than
writing `Position`, `Rotation`, or the rendered transform. A target component
is consumed, and a dynamic body's pose is an output.

Register `PhysicsModule3D` before gameplay that writes intent. The
`all-in-one` example contains the walkable 3D physics room.

## Read collision events

Both backends republish `Events<CollisionEvent2D>` or
`Events<CollisionEvent3D>` every frame. A function system can read them
directly:

```rust
# extern crate ignit;
use ignit::ecs::{Events, Res};
use ignit::physics::CollisionPhase;
use ignit::physics_2d::CollisionEvent2D;

fn log_collision_starts(events: Res<Events<CollisionEvent2D>>) {
    for event in events.read() {
        if event.phase == CollisionPhase::Started {
            let _ = (event.a, event.b, event.sensor);
        }
    }
}
```

`a` and `b` are entity handles; `event.involves(entity)` and
`event.other(entity)` help filter a stored target. The event is published for
the current frame only. Do not clear or drain this queue; the physics module
manages it. If several systems react, each reads the same event. Store a
persistent result such as “inside the trigger” in a component or resource.

Contact-force events are separate and opt-in with
`Collider2D::with_contact_force_events` or
`Collider3D::with_contact_force_events`. For raycasts and shape queries, use
the `PhysicsWorld2D` or `PhysicsWorld3D` resource; results are entity handles.

## Related

- [Physics overview](../physics/index.html)
- [2D physics](../physics/2d.md) and [3D physics](../physics/3d.md)
- [Commands, events, and frame boundaries](../concepts/ecs/commands-events.md)
- [Patterns and pitfalls](../concepts/ecs/patterns.md)
