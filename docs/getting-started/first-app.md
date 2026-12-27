# Your first app

An Ignit application is an `App` plus a set of `Module`s. A module is a plugin:
its `setup` receives the ECS world and the `wgpu` device and queue once at
startup, spawns entities or inserts resources, and returns the systems that run
every frame.

This page shows the whole shape in one example: the entry point, a module, and a
small scene with a camera, a cube, a floor, and a light.

## Entry point

Applications normally use the `#[ignit::main]` attribute. Apply it to a
function that receives the result of building the `winit` event loop; the macro
generates the desktop `run()` plus the Android and iOS entry points:

```rust
# extern crate ignit;
# struct MyGame;
# impl ignit::app::Module for MyGame {
#     fn setup(
#         &self,
#         _ecs: &mut ignit::ecs::World,
#         _device: &ignit::wgpu::Device,
#         _queue: &ignit::wgpu::Queue,
#     ) -> Vec<Box<dyn ignit::ecs::System>> {
#         vec![]
#     }
# }
#[ignit::main]
pub fn entrypoint(
    event_loop: Result<
        ignit::winit::event_loop::EventLoop<()>,
        ignit::winit::error::EventLoopError,
    >,
) {
    let event_loop = event_loop.expect("event loop");
    let settings = ignit::app::AppSettings {
        name: "My Game".into(),
        ..Default::default()
    };

    ignit::app::App::new()
        .add_module(MyGame)
        .liftoff(event_loop, settings)
        .expect("run");
}
```

`src/main.rs` then only contains `fn main() { my_game::run(); }`, where
`my_game` is the crate containing `entrypoint`. The generated templates are set
up this way. `liftoff` owns the event loop and does not return until the app
exits.

## A minimal scene

The example below spawns a camera, a cube on a floor, and a point light. Most
camera settings use `CameraDescriptor::default()`, and the engine's default
generated sky provides ambient image-based lighting, so no environment setup is
needed. The `no_run` marker is only there because doctests have no GPU or
window; the code is a normal application.

```rust no_run
# extern crate ignit;
use std::sync::Arc;

use ignit::app::{App, AppSettings, Module, sys_camera_controller};
use ignit::cgmath::{Point3, Rad, Vector3};
use ignit::ecs::{System, World};
use ignit::ecs_bridge::{
    ActiveCamera, CameraDescriptor, CursorGrabConfig, LightDescriptor, LightDirty, ModelDescriptor,
    ModelDirty, ModelInstances, Position, Rotation,
};
use ignit::procgeo::scene::{
    EntityDescriptor, SceneBuilder, SceneMaterial, SceneShape, TransformDef,
};

struct GameModule;

impl Module for GameModule {
    fn setup(
        &self,
        ecs: &mut World,
        _device: &ignit::wgpu::Device,
        _queue: &ignit::wgpu::Queue,
    ) -> Vec<Box<dyn System>> {
        // Camera: defaults fill in FOV, projection, near/far, and gamma.
        let mut look = Rotation::identity();
        look.rotate_yaw(Rad(std::f32::consts::FRAC_PI_2));
        look.rotate_pitch(Rad(-0.3));
        let camera = ecs.spawn_bundle((
            CameraDescriptor::default(),
            Position(Point3::new(0.0, 3.0, 5.0)),
            look,
        ));
        ecs.insert_resource(ActiveCamera(camera));
        ecs.insert_resource(CursorGrabConfig(true));

        // Build a floor and a cube with procgeo and attach them as models.
        let mut scene = SceneBuilder::new();
        scene.add_material(
            "floor",
            SceneMaterial::Color {
                albedo: [0.2, 0.2, 0.25, 1.0],
                metallic: 0.0,
                roughness: 0.95,
            },
        );
        scene.add_material(
            "cube",
            SceneMaterial::Color {
                albedo: [0.9, 0.3, 0.2, 1.0],
                metallic: 0.0,
                roughness: 0.5,
            },
        );
        scene.add_entity(EntityDescriptor {
            physics: None,
            id: None,
            label: Some("Floor".into()),
            shape: SceneShape::Plane {
                size: [10.0, 10.0],
                subdivisions: 2,
            },
            material: "floor".into(),
            material_override: None,
            transform: TransformDef::default(),
        });
        scene.add_entity(EntityDescriptor {
            physics: None,
            id: None,
            label: Some("Cube".into()),
            shape: SceneShape::Box {
                size: [1.0, 1.0, 1.0],
            },
            material: "cube".into(),
            material_override: None,
            transform: TransformDef {
                position: [0.0, 0.5, 0.0],
                ..Default::default()
            },
        });

        for (mesh, material, transform) in scene.build() {
            let mut instances = ModelInstances::new();
            instances.add_instance(transform);
            ecs.spawn_bundle((
                ModelDescriptor {
                    label: "model".into(),
                    mesh: Arc::new(mesh),
                    materials: vec![material],
                },
                instances,
                ModelDirty(true),
            ));
        }

        // One point light. The default generated sky supplies ambient IBL.
        ecs.spawn_bundle((
            LightDescriptor::new_point(Vector3::new(1.0, 1.0, 1.0), 50.0),
            Position(Point3::new(3.0, 5.0, 3.0)),
            LightDirty(true),
        ));

        vec![sys_camera_controller()]
    }
}

# fn main() -> Result<(), ignit::winit::error::EventLoopError> {
let event_loop = ignit::winit::event_loop::EventLoop::builder().build()?;
let settings = AppSettings {
    name: "My Game".into(),
    fullscreen: false,
    ..AppSettings::default()
};

App::new()
    .add_module(GameModule)
    .liftoff(event_loop, settings)
# }
```

## What just happened

- `setup` runs once. It spawns entities and inserts resources; nothing renders
  until the first redraw.
- **Descriptors** (`CameraDescriptor`, `ModelDescriptor`, `LightDescriptor`)
  are plain data. Realization systems turn them into GPU resources; the engine
  also realizes a default sky when no environment descriptor is set. Mutate a
  descriptor and set the matching dirty flag to re-realize it. See
  [Descriptors and realization](../concepts/descriptors.md).
- Modules return systems. The runtime merges every module's systems into one
  conflict-batched game schedule, so registration order is the only ordering
  guarantee unless you use explicit ordering. See
  [Schedules and the frame](../concepts/schedules.md).
- Everything lives in the ECS: the camera, the scene, the light, and the systems
  that update them. See [The ECS is the engine](../concepts/ecs.md).

## Where to go next

- [The ECS is the engine](../concepts/ecs.md) — the data model behind every
  engine feature.
- [Cookbook](../cookbook/index.html) — goal-based patterns for spawning,
  systems, queries, events, and physics.
- [Descriptors and realization](../concepts/descriptors.md) — why descriptors
  are not rendered directly.
- [Core, modules, and replaceable backends](../concepts/architecture.md) — how
  the engine is assembled and what you can replace.
- [Rendering overview](../rendering/index.html), [Physics overview](../physics/index.html),
  [Audio overview](../audio/index.html), and [UI overview](../ui/index.html) —
  feature guides.
