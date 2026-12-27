# Coming from Unity

Unity centres on `GameObject`s that carry components and `MonoBehaviour`
scripts. Ignit keeps composition but separates identity, data, and behaviour:
an entity is an identity, components are plain data, and systems hold the code.

## Concept map

| Unity | Ignit | Read |
|---|---|---|
| `GameObject` | [`Entity`](https://docs.rs/ignit/latest/ignit/ecs/struct.Entity.html) plus attached components | [Entities, components, and resources](../concepts/ecs/entities-components-resources.md) |
| Built-in component | Plain component type; no registration or derive required | [Entities, components, and resources](../concepts/ecs/entities-components-resources.md) |
| `MonoBehaviour` fields | Data components; no script component owns behaviour | [Systems and queries](../concepts/ecs/systems-and-queries.md) |
| `Update` | A system in the game schedule, not a per-object callback | [Write a system](../cookbook/systems.md) |
| `FixedUpdate` | Physics module step; gameplay writes movement intent | [Add physics to an object](../cookbook/add-physics.md) |
| `Transform` | [`Transform2D`](https://docs.rs/ignit/latest/ignit/ecs_bridge/struct.Transform2D.html) in 2D; [`Position`](https://docs.rs/ignit/latest/ignit/ecs_bridge/struct.Position.html) and [`Rotation`](https://docs.rs/ignit/latest/ignit/ecs_bridge/struct.Rotation.html) for gameplay in 3D | [Descriptors and realization](../concepts/descriptors.md) |
| `Instantiate` / `Destroy` | `spawn_bundle` / `despawn_entity`; [`Commands`](https://docs.rs/ignit/latest/ignit/ecs/struct.Commands.html) from systems | [Spawn an entity](../cookbook/spawn-an-entity.md), [Change the world from a system](../cookbook/commands.md) |
| `GetComponent`, tags, `FindObjectOfType` | Stored `Entity`, marker components, queries | [Query components](../cookbook/query-components.md), [Keep track of an entity](../cookbook/entity-handles.md) |
| `OnCollisionEnter` / trigger callbacks | [`Events<CollisionEvent3D>`](https://docs.rs/ignit/latest/ignit/ecs/struct.Events.html) or `CollisionEvent2D` | [Add physics to an object](../cookbook/add-physics.md) |
| `ScriptableObject` | Resource or descriptor | [Use a resource](../cookbook/resources.md) |
| Coroutine | Component or resource state advanced by a system | [Write a system](../cookbook/systems.md) |
| UI button callback | Read `UiEvent` / `UiAction` in a system | [UI overview](../ui/index.html) |

## A spinning `GameObject`

In Unity the object, its transform, and its behaviour are one scene object:

```csharp
public class Spinner : MonoBehaviour
{
    public float degreesPerSecond = 90f;

    void Update()
    {
        transform.Rotate(0f, degreesPerSecond * Time.deltaTime, 0f);
    }
}
```

In Ignit the same thing is built from three separate pieces. Register
`Scene2DModule` before `Game` so the shape is drawn.

### Component definition

A component is plain data. It does not own behaviour.

```rust
# extern crate ignit;
// `Spin` is a component: any `Debug + Send + Sync` value qualifies.
#[derive(Debug)]
struct Spin(f32);
```

### Entity definition

The engine already provides `Transform2D` and `Shape2D`. An entity has no class;
its definition is the component bundle it is spawned with.

```rust
# extern crate ignit;
# use ignit::cgmath::Vector2;
# use ignit::ecs::{Entity, World};
# use ignit::ecs_bridge::{Shape2D, Transform2D};
# #[derive(Debug)]
# struct Spin(f32);
// Spawn an entity with a 2D shape, transform, and spin value.
fn spawn_spinner(ecs: &mut World) -> Entity {
    ecs.spawn_bundle((
        Transform2D::from_translation(Vector2::new(0.0, 0.0)),
        Shape2D::quad(Vector2::new(0.6, 0.6), [0.9, 0.4, 0.2, 1.0]),
        Spin(90.0_f32.to_radians()),
    ))
}
```

### Module definition

The module creates the entity in `setup` and returns the system that updates
matching entities every tick.

```rust
# extern crate ignit;
# use ignit::app::Module;
# use ignit::cgmath::Vector2;
# use ignit::ecs::{
#     Commands, ComponentAccess, Entity, Query, Read, System, World, Write,
# };
# use ignit::ecs_bridge::{DeltaTime, Shape2D, Transform2D};
# use ignit::wgpu::{Device, Queue};
# #[derive(Debug)]
# struct Spin(f32);
# fn spawn_spinner(ecs: &mut World) -> Entity {
#     ecs.spawn_bundle((
#         Transform2D::from_translation(Vector2::new(0.0, 0.0)),
#         Shape2D::quad(Vector2::new(0.6, 0.6), [0.9, 0.4, 0.2, 1.0]),
#         Spin(90.0_f32.to_radians()),
#     ))
# }
struct Game;

impl Module for Game {
    fn setup(
        &self,
        ecs: &mut World,
        _device: &Device,
        _queue: &Queue,
    ) -> Vec<Box<dyn System>> {
        spawn_spinner(ecs);
        vec![Box::new(SpinSystem::new())]
    }
}

// A system is not attached to one object. It declares the data it touches and
// runs for every matching entity.
struct SpinSystem {
    access: ComponentAccess,
}

impl SpinSystem {
    fn new() -> Self {
        Self {
            access: ComponentAccess::new()
                .reads::<Spin>()
                .writes::<Transform2D>(),
        }
    }
}

impl System for SpinSystem {
    fn name(&self) -> &str {
        "spin"
    }

    fn access(&self) -> &ComponentAccess {
        &self.access
    }

    fn run(&mut self, world: &World, _commands: &mut Commands) {
        let delta = world
            .get_resource::<DeltaTime>()
            .map_or(0.0, |time| time.0 as f32);
        let mut query: Query<(Write<Transform2D>, Read<Spin>)> =
            Query::new(world);
        for (transform, spin) in query.iter() {
            transform.rotation += spin.0 * delta;
        }
    }
}
```

There is no `GameObject` class to subclass. The entity is only an identity,
`Spin` and `Shape2D` are data, and `SpinSystem` is selected by the components it
asks for. Register the module in `App` with `add_module(Game)`.

## What else changes

`GetComponent` is typed access. A system with an `Entity` reads that entity's
component store or queues a replacement; a system that wants all matching
entities uses a query. Tags become marker components, and named-object search
becomes a stored handle or an explicit scan. There is no component method that
runs for its object, so a `MonoBehaviour` that owns health, a timer, and movement
usually becomes several data components and one or more systems. Use a marker
component and a `Without<Disabled>` filter when behaviour must be conditional.

`Parent` and [`Children`](https://docs.rs/ignit/latest/ignit/ecs/struct.Children.html)
record a relationship but do not propagate transforms. Prefab inheritance
becomes spawn functions and bundles. A visible 3D model is moved through the
engine's model components, not by assuming that attaching `Position` alone
changes what is rendered; a physics body owns its simulated pose and writes it
back to the rendered model. The current model setup is shown in the
[first app](../getting-started/first-app.md).
