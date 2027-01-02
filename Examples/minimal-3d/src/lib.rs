//! Minimal procedural 3D example.
//!
//! Loads a small scene from `Assets/Scenes/minimal_3d.ron` with a cube on a
//! plane, a camera, a spotlight, and a generated sky, together with the unified
//! editor and debug overlays. Run with `cargo run -p template_minimal_3d` from
//! the repository root or `cargo run` from this directory.
use std::sync::{Arc, Mutex};

use ignit::app::{
    App, AppSettings, Module, RenderSettings, sys_camera_controller, sys_ortho_dolly,
};
use ignit::cgmath::{InnerSpace, Point3, Quaternion, Rad, Vector3};
use ignit::ecs::{System, World};
use ignit::ecs_bridge::{
    ActiveCamera, CameraDescriptor, CursorGrabConfig, EnvironmentDescriptorResource,
    LightDescriptor, LightDirty, ModelDescriptor, ModelDirty, ModelInstances, Position, Rotation,
};
#[cfg(not(any(target_os = "android", target_os = "ios")))]
use ignit::logging;
use ignit::logging::{error, info};
use ignit::procgeo::scene::{SceneBuilder, SceneEnvironment, SceneLight, SceneLightKind};
use ignit::resources::{
    GeneratedSkyParameters, SamplingType, ShadowCaster, WorldEnvironmentDescriptor,
};

/// Cargo package name used as the window title.
pub const NAME: &str = env!("CARGO_PKG_NAME");

/// Asset-root path of the example scene document.
const SCENE_PATH: &str = "Scenes/minimal_3d.ron";

/// Starts the minimal 3D example on the current platform.
#[ignit::main]
pub fn entrypoint(
    event_loop_result: Result<
        ignit::winit::event_loop::EventLoop<()>,
        ignit::winit::error::EventLoopError,
    >,
) {
    ensure_asset_working_directory();
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    logging::init();

    let event_loop = event_loop_result.expect("Event Loop failure");

    // The debug overlay renders through the same text engine as the UI layer.
    let ui_text = Arc::new(Mutex::new(ignit::ui_text::TextEngine::new()));

    let app_settings = AppSettings {
        fullscreen: std::env::var("IGNIT_FULLSCREEN").map_or(true, |value| value != "0"),
        name: NAME.to_string(),
        back_presses_to_exit: 3,
        ..AppSettings::default()
    };

    match App::new()
        .add_module(ignit::ui_render::UiRenderModule::new(ui_text))
        .add_module(GameModule)
        .add_module(ignit::debug_ui::DebugUiModule::new().without_toggle())
        .add_module(ignit::editor_app::EditorAppModule::new(
            ignit::editor_app::EditorAppSettings {
                title: NAME.to_string(),
                initial_document: Some(SCENE_PATH.to_string()),
                toggle_key: Some(ignit::winit::keyboard::KeyCode::F1),
                start_visible: false,
                manage_debug_ui: true,
                ..Default::default()
            },
        ))
        .add_module(ignit::touch_ui::TouchUiModule)
        .add_module(ignit::audio::AudioModule::new())
        .liftoff(event_loop, app_settings)
    {
        Ok(()) => info!("Cleanly exited!"),
        Err(e) => error!("Runtime failure: {e:?}"),
    }
}

struct GameModule;

impl Module for GameModule {
    fn setup(
        &self,
        ecs: &mut World,
        _device: &ignit::wgpu::Device,
        _queue: &ignit::wgpu::Queue,
    ) -> Vec<Box<dyn System>> {
        ecs.insert_resource(CursorGrabConfig(true));

        let resolved =
            match ignit::scene_document::resolve_scene_document_from_file_manager(SCENE_PATH) {
                Ok(resolved) => resolved,
                Err(error) => {
                    error!("Failed to load scene '{SCENE_PATH}': {error}");
                    return vec![sys_camera_controller(), sys_ortho_dolly()];
                }
            };
        let Some(scene) = resolved.document.as_scene_3d() else {
            error!("Scene '{SCENE_PATH}' is not a 3D scene document");
            return vec![sys_camera_controller(), sys_ortho_dolly()];
        };

        spawn_scene(ecs, scene);
        info!("Loaded scene '{SCENE_PATH}'");

        vec![sys_camera_controller(), sys_ortho_dolly()]
    }
}

/// Spawns the authored scene document's models, lights, camera, and environment.
fn spawn_scene(ecs: &mut World, scene: &SceneBuilder) {
    if let Some(environment) = &scene.environment {
        ecs.insert_resource(EnvironmentDescriptorResource(Some(environment_descriptor(
            environment,
        ))));
        if let Some(mut settings) = ecs.get_resource_mut::<RenderSettings>() {
            settings.exposure = environment.exposure;
        }
    }

    let built = scene.build();
    for (descriptor, (mesh, material, transform)) in scene.entities.iter().zip(built) {
        let mut instances = ModelInstances::new();
        instances.add_instance(transform);
        ecs.spawn_bundle((
            ModelDescriptor {
                label: descriptor
                    .label
                    .clone()
                    .or_else(|| descriptor.id.clone())
                    .unwrap_or_else(|| "procgeo".to_string()),
                mesh: Arc::new(mesh),
                materials: vec![material],
            },
            instances,
            ModelDirty(true),
        ));
    }

    for light in &scene.lights {
        let entity = ecs.spawn_bundle((
            light_descriptor(light),
            Position(Point3::new(
                light.position[0],
                light.position[1],
                light.position[2],
            )),
            LightDirty(true),
        ));
        if matches!(light.kind, SceneLightKind::Spot) {
            ecs.attach_component(
                &entity,
                ShadowCaster {
                    cascade_count: 0,
                    bias: 0.0002,
                    ..Default::default()
                },
            )
            .unwrap();
        }
    }

    if let Some(camera) = &scene.camera {
        let entity = ecs.spawn_bundle((
            CameraDescriptor {
                label: camera
                    .label
                    .clone()
                    .unwrap_or_else(|| "Default".to_string()),
                fovy: Rad(camera.fovy_degrees.to_radians()),
                near: camera.near,
                far: camera.far,
                ..CameraDescriptor::default()
            },
            Position(Point3::new(
                camera.position[0],
                camera.position[1],
                camera.position[2],
            )),
            Rotation(Quaternion::new(
                camera.rotation[0],
                camera.rotation[1],
                camera.rotation[2],
                camera.rotation[3],
            )),
        ));
        ecs.insert_resource(ActiveCamera(entity));
    }
}

fn light_descriptor(light: &SceneLight) -> LightDescriptor {
    let color = Vector3::new(light.color[0], light.color[1], light.color[2]);
    let direction =
        Vector3::new(light.direction[0], light.direction[1], light.direction[2]).normalize();
    match light.kind {
        SceneLightKind::Point => {
            LightDescriptor::new_point(color, light.intensity).with_range(light.range)
        }
        SceneLightKind::Directional => {
            LightDescriptor::new_directional(direction, color, light.intensity)
                .with_range(light.range)
        }
        SceneLightKind::Spot => LightDescriptor::new_spot(
            color,
            light.intensity,
            direction,
            light.inner_cone_angle,
            light.outer_cone_angle,
        )
        .with_range(light.range),
    }
}

fn environment_descriptor(environment: &SceneEnvironment) -> WorldEnvironmentDescriptor {
    if let Some(path) = environment
        .sky
        .as_deref()
        .filter(|path| !path.trim().is_empty())
    {
        WorldEnvironmentDescriptor::FromFile {
            cube_face_size: 256,
            path: path.to_string(),
            sampling_type: SamplingType::GaussianBlur,
            custom_specular_mip_level_count: Some(3),
        }
    } else {
        WorldEnvironmentDescriptor::Generated {
            cube_face_size: 256,
            sampling_type: SamplingType::GaussianBlur,
            custom_specular_mip_level_count: Some(3),
            parameters: Some(GeneratedSkyParameters::default()),
            dynamic: true,
        }
    }
}

/// Ensures the example's runtime assets resolve when launched from the
/// workspace root with `cargo run -p template_minimal_3d`.
fn ensure_asset_working_directory() {
    if std::path::Path::new("Assets").is_dir() {
        return;
    }
    let manifest_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    if manifest_dir.join("Assets").is_dir() {
        let _ = std::env::set_current_dir(manifest_dir);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ignit::scene_document::{SceneDocument, SceneKind};

    fn bundled_document() -> SceneDocument {
        SceneDocument::from_ron(include_str!("../Assets/Scenes/minimal_3d.ron"))
            .expect("bundled minimal 3D scene must parse")
    }

    #[test]
    fn scene_document_parses_with_stable_ids_and_scene_content() {
        let document = bundled_document();
        assert_eq!(document.kind(), SceneKind::Scene3D);
        let scene = document
            .as_scene_3d()
            .expect("minimal 3D document must contain a 3D scene");

        let ids: Vec<&str> = scene
            .entities
            .iter()
            .map(|entity| entity.id.as_deref().expect("entity ID"))
            .collect();
        assert_eq!(ids, vec!["floor", "cube"]);
        assert_eq!(scene.entities[0].label.as_deref(), Some("Floor"));
        assert_eq!(scene.entities[1].label.as_deref(), Some("Cube"));
        assert!(scene.materials.contains_key("floor"));
        assert!(scene.materials.contains_key("cube"));
        assert_eq!(scene.lights.len(), 1);
        assert_eq!(scene.lights[0].kind, SceneLightKind::Spot);
        assert_eq!(scene.lights[0].id.as_deref(), Some("spotlight"));
        let camera = scene.camera.as_ref().expect("scene camera");
        assert_eq!(camera.id.as_deref(), Some("camera"));
        assert_eq!(camera.position, [0.0, 3.0, 5.0]);
        assert_eq!(camera.fovy_degrees, 45.0);
        assert_eq!(camera.far, 10000.0);
        let environment = scene.environment.as_ref().expect("scene environment");
        assert_eq!(environment.sky, None);
        assert_eq!(environment.exposure, 1.0);
    }

    #[test]
    fn spawn_scene_builds_runtime_models_lights_camera_and_environment() {
        let document = bundled_document();
        let scene = document
            .as_scene_3d()
            .expect("minimal 3D document must contain a 3D scene");
        let mut world = World::new();
        world.insert_resource(RenderSettings::default());

        spawn_scene(&mut world, scene);

        assert_eq!(
            world
                .get_component_store::<ModelDescriptor>()
                .expect("model descriptors")
                .dense
                .len(),
            2
        );
        let light_index = world
            .get_component_store::<LightDescriptor>()
            .expect("light descriptors")
            .dense[0];
        let light = world
            .get_component_store::<LightDescriptor>()
            .unwrap()
            .get_component(light_index)
            .expect("light descriptor")
            .clone();
        assert_eq!(light.range, 10.0);
        let expected_direction =
            (Point3::new(0.0, 0.5, 0.0) - Point3::new(3.0, 5.0, 3.0)).normalize();
        assert!((light.direction - expected_direction).magnitude() < 1.0e-5);
        let caster = world
            .get_component_store::<ShadowCaster>()
            .unwrap()
            .get_component(light_index)
            .expect("spot shadow caster")
            .clone();
        assert_eq!(caster.cascade_count, 0);
        assert_eq!(caster.bias, 0.0002);
        assert_eq!(world.entities().count(), 4);

        let active = world
            .get_resource::<ActiveCamera>()
            .expect("active camera")
            .0;
        let camera = world
            .get_component_store::<CameraDescriptor>()
            .unwrap()
            .get_component(active.index)
            .expect("camera descriptor")
            .clone();
        assert!((camera.fovy.0 - std::f32::consts::FRAC_PI_4).abs() < 1.0e-6);
        assert_eq!(camera.far, 10000.0);
        let position = world
            .get_component_store::<Position>()
            .unwrap()
            .get_component(active.index)
            .expect("camera position")
            .0;
        assert_eq!(position, Point3::new(0.0, 3.0, 5.0));
        let rotation = *world
            .get_component_store::<Rotation>()
            .unwrap()
            .get_component(active.index)
            .expect("camera rotation");
        let mut expected = Rotation::identity();
        expected.rotate_yaw(Rad(std::f32::consts::FRAC_PI_2));
        expected.rotate_pitch(Rad(-0.3));
        assert!((rotation.0.s - expected.0.s).abs() < 1.0e-5);
        assert!((rotation.0.v.x - expected.0.v.x).abs() < 1.0e-5);
        assert!((rotation.0.v.y - expected.0.v.y).abs() < 1.0e-5);
        assert!((rotation.0.v.z - expected.0.v.z).abs() < 1.0e-5);

        let environment = world
            .get_resource::<EnvironmentDescriptorResource>()
            .expect("environment resource")
            .0
            .clone()
            .expect("document environment enabled");
        assert!(matches!(
            environment,
            WorldEnvironmentDescriptor::Generated {
                cube_face_size: 256,
                dynamic: true,
                ..
            }
        ));
        assert_eq!(
            world.get_resource::<RenderSettings>().unwrap().exposure,
            1.0
        );
    }
}
