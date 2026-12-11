# Getting started

Ignit is a cross-platform real-time 3D rendering engine and framework written in
Rust. It renders PBR scenes with `wgpu` and WGSL, and ships an ECS, a retained UI
stack, opt-in Rapier physics, a glTF importer, and an editor.

Supported platforms are Windows, Linux, and macOS; Android runs but needs
periodic upkeep, and iOS is simulator-only for now.

## Create a project

The `ignit` CLI scaffolds projects from the official templates and drives
desktop, Android, and iOS builds:

```shell
cargo install ignit-cli
ignit init my-game --template all-in-one
cd my-game
ignit run
```

`ignit init` supports `minimal-3d`, `minimal-2d`, `all-in-one`, and `ui`. The
same code lives in `Examples/` in the repository, so every template is a
runnable workspace example and a reference for the API in this guide.

To depend on the engine directly:

```toml
[dependencies]
ignit = "1.7"
```

Physics backends are opt-in. Enable `physics2d`, `physics3d`, or both; neither
Rapier backend is compiled unless you ask for it. See [Feature flags].

## Anatomy of an application

An Ignit application combines `Module`s with `App`. A module is a plugin: its
`setup` receives the ECS world and the `wgpu` device/queue once at startup and
returns the systems that run every frame.

The `#[ignit::main]` attribute takes over the platform entry points. Apply it to
a function that receives the result of building the `winit` event loop, and the
macro generates the desktop `run()` plus the Android and iOS entry points:

```text
#[ignit::main]
pub fn entrypoint(
    event_loop: Result<
        ignit::winit::event_loop::EventLoop<()>,
        ignit::winit::error::EventLoopError,
    >,
) {
    let event_loop = event_loop.expect("event loop");
    // build the App and call liftoff
}
```

`src/main.rs` then only contains `fn main() { my_game::run(); }`. In an
application crate that depends on the facade this is the recommended entry
point; the `ignit` crate cannot use its own attribute in a doctest, so the
example below builds the event loop explicitly. Both forms are equivalent.

## A complete scene

The example below spawns a camera, a generated sky, two procedural meshes, and a
spot light. It is the same shape as `Examples/minimal-3d`, minus the editor and
debug modules. The `no_run` attribute is only there because doctests have no GPU
or window.

```no_run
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
- Descriptors (`CameraDescriptor`, `ModelDescriptor`, `LightDescriptor`,
  `WorldEnvironmentDescriptor`) become GPU resources through realization
  systems. Mutate the descriptor and set the matching dirty flag to re-realize.
- Modules return systems. The runtime merges every module's systems into one
  conflict-batched game schedule, so registration order is the only ordering
  guarantee unless you use explicit sets.
- `liftoff` owns the event loop and never returns until the app exits.

## Next

- [Modules and schedules] — plugins, systems, commands, and frame order.
- [Rendering and assets] — descriptors, render settings, overlays, and import.
- [Physics] — the opt-in 2D and 3D backends.
- [UI] — the retained UI stack and documents.
- [Feature flags] — Cargo features and defaults.

Runnable references: `Examples/minimal-3d`, `Examples/minimal-2d`,
`Examples/all-in-one`, `Examples/ui`, and `Examples/editor`.

[Modules and schedules]: crate::guide::modules_and_schedules
[Rendering and assets]: crate::guide::rendering_and_assets
[Physics]: crate::guide::physics
[UI]: crate::guide::ui
[Feature flags]: crate::guide::feature_flags
