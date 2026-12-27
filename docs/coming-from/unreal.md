# Coming from Unreal Engine

Unreal applications are built from `UObject`s, `Actor`s, components, and
subsystems, often assembled in Blueprints. Ignit has a smaller core: an entity
is an identity, components are data, resources hold world-wide values, and
systems contain the logic.

## Concept map

| Unreal | Ignit | Read |
|---|---|---|
| `Actor` in a level | [`Entity`](https://docs.rs/ignit/latest/ignit/ecs/struct.Entity.html) with components | [Entities, components, and resources](../concepts/ecs/entities-components-resources.md) |
| Actor component | Plain data component; no attached behaviour object | [Entities, components, and resources](../concepts/ecs/entities-components-resources.md) |
| `Tick` / actor update | System in the game schedule | [Write a system](../cookbook/systems.md) |
| `SpawnActor` / `DestroyActor` | `spawn_bundle` / `despawn_entity`; [`Commands`](https://docs.rs/ignit/latest/ignit/ecs/struct.Commands.html) from systems | [Spawn an entity](../cookbook/spawn-an-entity.md), [Change the world from a system](../cookbook/commands.md) |
| `GameInstance`, `WorldSubsystem` | Resource or module | [Use a resource](../cookbook/resources.md), [Writing a module](../extending/writing-a-module.md) |
| Delegate / dispatcher | [`Events<T>`](https://docs.rs/ignit/latest/ignit/ecs/struct.Events.html) queue | [Send and consume events](../cookbook/events.md) |
| `FindActor`, tags, interfaces | Stored `Entity`, marker components, queries | [Query components](../cookbook/query-components.md) |
| `USTRUCT` / `UCLASS` data | Plain Rust data; components need `Debug + Send + Sync` | [Entities, components, and resources](../concepts/ecs/entities-components-resources.md) |
| Blueprint graph | Rust systems selected by component data | [Systems and queries](../concepts/ecs/systems-and-queries.md) |
| Physics body / collision component | Physics components; gameplay writes intent | [Add physics to an object](../cookbook/add-physics.md) |
| Actor transform | [`Transform2D`](https://docs.rs/ignit/latest/ignit/ecs_bridge/struct.Transform2D.html) in 2D; [`Position`](https://docs.rs/ignit/latest/ignit/ecs_bridge/struct.Position.html) and [`Rotation`](https://docs.rs/ignit/latest/ignit/ecs_bridge/struct.Rotation.html) for 3D gameplay | [Descriptors and realization](../concepts/descriptors.md) |
| `UObject` lifetime | [`World`](https://docs.rs/ignit/latest/ignit/ecs/struct.World.html) ownership and generation-checked handles | [Keep track of an entity](../cookbook/entity-handles.md) |

## A spinning `Actor`

In Unreal an actor owns its tick and moves its own component:

```cpp
UCLASS()
class ASpinner : public AActor
{
    GENERATED_BODY()

public:
    ASpinner()
    {
        PrimaryActorTick.bCanEverTick = true;
    }

    virtual void Tick(float DeltaSeconds) override
    {
        Super::Tick(DeltaSeconds);
        AddActorLocalRotation(FRotator(0.f, 90.f * DeltaSeconds, 0.f));
    }
};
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

Register the module with `add_module(Game)`. There is no actor class to
subclass and no per-actor tick. A “custom actor type” becomes a spawn helper or
bundle plus the systems that understand its data.

## What else changes

There is no actor class hierarchy, reflection system, Blueprint VM, or
built-in gameplay framework of game mode, player controller, and pawn. Those
become ordinary components and systems, with world-wide rules in resources.
That is more code up front, but rendering, physics, audio, and UI do not need
special actor subclasses.

Lifetime is explicit. Despawning invalidates the `Entity`; holding a handle does
not keep it alive, and stale handles are rejected by generation. Long-lived
objects are normally spawned in setup and their handles passed to systems.
Runtime spawns return command placeholders only until the schedule ends.

Transforms also need explicit ownership. A visible 3D model is moved through the
engine's model components, not by assuming that attaching `Position` alone
changes what is rendered. A physics body owns its simulated pose and writes it
back to the rendered model. Parent/child components record a relationship but
do not inherit transforms.

Settings and data assets are plain Rust values, descriptors, or resources
rather than reflected classes. Engine descriptors are realized into GPU state
and carry dirty flags; gameplay does not hold `wgpu` objects in components.
