# Use a resource

A resource is a single value owned by the world, keyed by its type. Use it for
global state such as a score, configuration, or the selected camera.

## Insert the value in setup

```rust
# extern crate ignit;
use ignit::app::Module;
use ignit::ecs::{System, World};
use ignit::wgpu::{Device, Queue};

#[derive(Debug)]
struct Score(u32);

struct Game;

impl Module for Game {
    fn setup(
        &self,
        ecs: &mut World,
        _device: &Device,
        _queue: &Queue,
    ) -> Vec<Box<dyn System>> {
        ecs.insert_resource(Score(0));
        vec![]
    }
}
```

`insert_resource` requires the value to be `Send + Sync`. Inserting another
value of the same type replaces the previous resource.

## Read and write with function systems

Function systems can ask for `Res<T>` or `ResMut<T>`. The ECS injects the
resource and records the access automatically:

```rust
# extern crate ignit;
use ignit::ecs::{Res, ResMut};

#[derive(Debug)]
struct Score(u32);

fn award_points(mut score: ResMut<Score>) {
    score.0 += 5;
}

fn announce(score: Res<Score>) {
    let _ = score.0;
}
```

Return the function from `setup` as a boxed system to put it in the game
schedule:

```rust
# extern crate ignit;
use ignit::ecs::{IntoSystem, ResMut, System, World};

#[derive(Debug)]
struct Score(u32);

fn award_points(mut score: ResMut<Score>) {
    score.0 += 5;
}

fn setup_systems(ecs: &mut World) -> Vec<Box<dyn System>> {
    ecs.insert_resource(Score(0));
    let award: Box<dyn System> = award_points.into_system();
    vec![award]
}
```

A function system whose required resource is absent does not run at all. That
is useful while a module is disabled, but it also means a missing
`insert_resource` produces no error. If the resource is optional, use a custom
system and handle `None`.

## Access and change the value directly

A custom system uses `world.get_resource` and `world.get_resource_mut`:

```rust
# extern crate ignit;
use ignit::ecs::{Commands, ComponentAccess, System, World};

#[derive(Debug)]
struct Score(u32);

struct TickScore {
    access: ComponentAccess,
}

impl TickScore {
    fn new() -> Self {
        Self {
            access: ComponentAccess::new().writes::<Score>(),
        }
    }
}

impl System for TickScore {
    fn name(&self) -> &str {
        "tick_score"
    }

    fn access(&self) -> &ComponentAccess {
        &self.access
    }

    fn run(&mut self, world: &World, _commands: &mut Commands) {
        if let Some(mut score) = world.get_resource_mut::<Score>() {
            score.0 += 1;
        }
    }
}
```

Resource changes are immediate. A function system with `ResMut<Score>` and a
system with `Res<Score>` conflict, so registration order decides which sees
the new value. Reading systems do not conflict with each other and may run in
parallel.

Resources are not structural changes: they do not need `Commands`. They also
have no automatic change notification or dirty flag; if another system needs
to know a value changed, store a flag, compare against stored state, or send
an event.

## Choose resource or component

Use a resource when exactly one value exists for the app. If each entity has its
own value, use a component even if only one entity exists today. Turning a
component into a resource later changes every query and system that touches
it; choosing by ownership makes that choice stable.

Engine resources such as `ActiveCamera`, `RenderSettings`, `InputSnapshot`,
`DeltaTime`, and `PhysicsWorld3D` follow the same rules. Read the type's docs
before mutating one so you respect its owner: physics owns simulated poses,
and gameplay owns intent.

## Related

- [Entities, components, and resources](../concepts/ecs/entities-components-resources.md)
- [Write a system](systems.md)
- [Send and consume events](events.md)
