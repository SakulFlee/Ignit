# Your first app

An Ignit application is an `App` plus a set of `Module`s. A module is a plugin:
its `setup` receives the ECS world and the `wgpu` device and queue once at
startup, spawns entities or inserts resources, and returns the systems that run
every frame.

This page shows the whole shape in one example: the entry point, a module, and
a small scene with a camera, an environment, procedural meshes, and a light.

## Entry point

Applications normally use the `#[ignit::main]` attribute. Apply it to a
function that receives the result of building the `winit` event loop; the macro
generates the desktop `run()` plus the Android and iOS entry points:

```rust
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

## A complete scene

The example below spawns a camera, a generated sky, two procedural meshes, and
a spot light. It has the same shape as `Examples/minimal-3d`, without the
editor and debug modules. The `no_run` marker is only there because doctests
have no GPU or window; the code is a normal application.

```rust no_run
use std::sync::Arc;

use ignit::app::{App, AppSettings, Module, sys_camera_controller, sys_ortho_dolly};
use ignit::cgmath::{InnerSpace, Point3, Rad, Vector3};
use ignit::ecs::{System, World};
use ignit::ecs_bridge::{
    ActiveCamera, CameraDescriptor, CursorGrabConfig, EnvironmentDescriptorResource,
    LightDescriptor, LightDirty, ModelDescriptor, ModelDirty, ModelInstances, Position, Rotation,
};
use ignit::procgeo::scene::{
    EntityDescriptor, SceneBuilder, SceneMaterial, SceneShape, TransformDef,
};
use ignit::resources::{
    GeneratedSkyParameters, SamplingType, ShadowCaster, WorldEnvironmentDescriptor,
};

struct GameModule;

impl Module for GameModule {
    fn setup(
        &self,
        ecs: &mut World,
        _device: &ignit::wgpu::Device,
        _queue: &ignit::wgpu::Queue,
    ) -> Vec<Box<dyn System>> {
        // Camera. `ActiveCamera` selects which camera the renderer realizes.
        let camera = ecs.spawn_entity();
        ecs.attach_component(
            &camera,
            CameraDescriptor {
                label: "Camera".into(),
                aspect: 16.0 / 9.0,
                fovy: Rad(std::f32::consts::FRAC_PI_4),
                projection_mode: Default::default(),
                ortho_height: 10.0,
                near: 0.1,
                far: 1000.0,
                global_gamma: 2.2,
            },
        )
        .unwrap();
        ecs.attach_component(&camera, Position(Point3::new(0.0, 3.0, 5.0)))
            .unwrap();
        let mut rotation = Rotation::identity();
        rotation.rotate_yaw(Rad(std::f32::consts::FRAC_PI_2));
        rotation.rotate_pitch(Rad(-0.3));
        ecs.attach_component(&camera, rotation).unwrap();
        ecs.insert_resource(ActiveCamera(camera));
        ecs.insert_resource(CursorGrabConfig(true));

        // A generated sky doubles as the IBL source for the scene.
        ecs.insert_resource(EnvironmentDescriptorResource(Some(
            WorldEnvironmentDescriptor::Generated {
                cube_face_size: 256,
                sampling_type: SamplingType::GaussianBlur,
                custom_specular_mip_level_count: Some(3),
                parameters: Some(GeneratedSkyParameters::default()),
                dynamic: true,
            },
        )));

        // Build meshes and materials with procgeo, then attach them as models.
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
            transform: TransformDef {
                position: [0.0, 0.5, 0.0],
                ..Default::default()
            },
        });

        for (mesh, material, transform) in scene.build() {
            let entity = ecs.spawn_entity();
            ecs.attach_component(
                &entity,
                ModelDescriptor {
                    label: "procgeo".into(),
                    mesh: Arc::new(mesh),
                    materials: vec![material],
                },
            )
            .unwrap();
            let mut instances = ModelInstances::new();
            instances.add_instance(transform);
            ecs.attach_component(&entity, instances).unwrap();
            ecs.attach_component(&entity, ModelDirty(true)).unwrap();
        }

        // A spot light aimed at the cube.
        let light_position = Point3::new(3.0, 5.0, 3.0);
        let target = Point3::new(0.0, 0.5, 0.0);
        let direction = (target - light_position).normalize();
        let light = ecs.spawn_entity();
        ecs.attach_component(
            &light,
            LightDescriptor::new_spot(
                Vector3::new(1.0, 1.0, 1.0),
                30.0,
                Vector3::new(direction.x, direction.y, direction.z),
                0.1,
                0.44,
            ),
        )
        .unwrap();
        ecs.attach_component(&light, Position(light_position)).unwrap();
        ecs.attach_component(&light, LightDirty(true)).unwrap();
        ecs.attach_component(
            &light,
            ShadowCaster {
                cascade_count: 0,
                bias: 0.0002,
                ..Default::default()
            },
        )
        .unwrap();

        // Free-fly camera controls and orthographic dollying.
        vec![sys_camera_controller(), sys_ortho_dolly()]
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
- **Descriptors** (`CameraDescriptor`, `ModelDescriptor`, `LightDescriptor`,
  `WorldEnvironmentDescriptor`) are plain data. Realization systems turn them
  into GPU resources. Mutate a descriptor and set the matching dirty flag to
  re-realize it. See [Descriptors and realization](../concepts/descriptors.md).
- Modules return systems. The runtime merges every module's systems into one
  conflict-batched game schedule, so registration order is the only ordering
  guarantee unless you use explicit ordering. See
  [Schedules and the frame](../concepts/schedules.md).
- Everything lives in the ECS: the camera, the scene, the light, and the systems
  that update them. See [The ECS is the engine](../concepts/ecs.md).

## Where to go next

- [The ECS is the engine](../concepts/ecs.md) — the data model behind every
  engine feature.
- [Descriptors and realization](../concepts/descriptors.md) — why descriptors
  are not rendered directly.
- [Core, modules, and replaceable backends](../concepts/architecture.md) — how
  the engine is assembled and what you can replace.
- [Rendering overview](../rendering/README.md), [Physics overview](../physics/README.md),
  [Audio overview](../audio/README.md), and [UI overview](../ui/README.md) —
  feature guides.
