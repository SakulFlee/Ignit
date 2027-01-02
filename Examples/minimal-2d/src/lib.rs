//! A minimal 2D scene loaded from `Assets/Scenes/minimal_2d.ron`.
//!
//! The scene document holds the shapes, camera, and background, with the
//! unified editor and debug overlays available in the app. Run with
//! `cargo run -p template_minimal_2d` from the repository root or `cargo run`
//! from this directory.
use ignit::app::{App, AppSettings, Module, Scene2DModule};
use ignit::ecs::{System, World};
use ignit::ecs_bridge::{
    ActiveCamera2D, Camera2DComponent, EnvironmentDescriptorResource, Shape2D, Transform2D,
};
use ignit::logging::{self, error, info};
use ignit::resources::WorldEnvironmentDescriptor;
use ignit::twod::{Camera2D, Scene2D, Scene2DBatch};

/// Cargo package name used as the window title.
pub const NAME: &str = env!("CARGO_PKG_NAME");

/// Asset-root path of the example scene document.
const SCENE_PATH: &str = "Scenes/minimal_2d.ron";

/// Starts the minimal 2D example on the current platform.
#[ignit::main]
pub fn entrypoint(
    event_loop_result: Result<
        ignit::winit::event_loop::EventLoop<()>,
        ignit::winit::error::EventLoopError,
    >,
) {
    ensure_asset_working_directory();
    #[cfg(not(target_os = "android"))]
    logging::init();

    let event_loop = event_loop_result.expect("Event Loop failure");

    // The debug overlay renders through the same text engine as the UI layer.
    let ui_text = std::sync::Arc::new(std::sync::Mutex::new(ignit::ui_text::TextEngine::new()));

    let app_settings = AppSettings {
        fullscreen: std::env::var("IGNIT_FULLSCREEN").map_or(true, |value| value != "0"),
        name: NAME.to_string(),
        back_presses_to_exit: 3,
        ..AppSettings::default()
    };

    match App::new()
        .add_module(ignit::ui_render::UiRenderModule::new(ui_text))
        .add_module(Scene2DModule::new())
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
        // A 2D-only scene has no use for the 3D skybox or its IBL textures.
        ecs.insert_resource(EnvironmentDescriptorResource(Some(
            WorldEnvironmentDescriptor::None,
        )));

        let resolved =
            match ignit::scene_document::resolve_scene_document_from_file_manager(SCENE_PATH) {
                Ok(resolved) => resolved,
                Err(error) => {
                    error!("Failed to load scene '{SCENE_PATH}': {error}");
                    return vec![];
                }
            };
        let Some(scene) = resolved.document.as_scene_2d() else {
            error!("Scene '{SCENE_PATH}' is not a 2D scene document");
            return vec![];
        };

        let shape_count = spawn_scene(ecs, scene);
        info!("Loaded scene '{SCENE_PATH}' with {shape_count} shapes");
        vec![]
    }
}

/// Spawns the authored scene document's shapes, camera, and background.
fn spawn_scene(ecs: &mut World, scene: &Scene2D) -> usize {
    if ecs.get_resource::<Scene2DBatch>().is_none() {
        ecs.insert_resource(Scene2DBatch::default());
    }
    if let Some(mut batch) = ecs.get_resource_mut::<Scene2DBatch>() {
        batch.set_background(scene.background);
    }

    for shape in &scene.shapes {
        let entity = ecs.spawn_entity();
        ecs.attach_component(&entity, Shape2D::from_scene_2d(shape))
            .unwrap();
        ecs.attach_component(
            &entity,
            Transform2D::from(scene.shape_world_transform(shape)),
        )
        .unwrap();
    }

    let camera = ecs.spawn_entity();
    let camera_component = scene
        .camera
        .as_ref()
        .map(Camera2DComponent::from_scene_2d)
        .unwrap_or_else(|| Camera2DComponent(Camera2D::default()));
    ecs.attach_component(&camera, camera_component).unwrap();
    ecs.insert_resource(ActiveCamera2D(camera));

    scene.shapes.len()
}

/// Ensures the example's runtime assets resolve when launched from the
/// workspace root with `cargo run -p template_minimal_2d`.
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
    use ignit::twod::{Scene2DCameraProjection, Scene2DShapeKind};

    fn bundled_document() -> SceneDocument {
        SceneDocument::from_ron(include_str!("../Assets/Scenes/minimal_2d.ron"))
            .expect("bundled minimal 2D scene must parse")
    }

    #[test]
    fn scene_document_parses_with_stable_ids_and_scene_content() {
        let document = bundled_document();
        assert_eq!(document.kind(), SceneKind::Scene2D);
        let scene = document
            .as_scene_2d()
            .expect("minimal 2D document must contain a 2D scene");

        let ids: Vec<&str> = scene
            .shapes
            .iter()
            .map(|shape| shape.id.as_deref().expect("shape ID"))
            .collect();
        assert_eq!(
            ids,
            vec!["quad", "circle", "triangle", "rectangle", "hexagon"]
        );
        assert_eq!(scene.shapes[0].shape, Scene2DShapeKind::Rect);
        assert_eq!(scene.shapes[1].shape, Scene2DShapeKind::Circle);
        assert_eq!(scene.shapes[2].shape, Scene2DShapeKind::Triangle);
        assert_eq!(scene.shapes[2].transform.rotation, 0.25);
        assert_eq!(
            scene.shapes[4].shape,
            Scene2DShapeKind::Polygon { edges: 6 }
        );
        let camera = scene.camera.as_ref().expect("scene camera");
        match camera.projection {
            Scene2DCameraProjection::Orthographic { eye, zoom, .. } => {
                assert_eq!(eye, [0.0, 0.0]);
                assert_eq!(zoom, 100.0);
            }
            ref other => panic!("expected an orthographic camera, got {other:?}"),
        }
        assert_eq!(scene.background, Some([0.0, 0.0, 0.0, 1.0]));
        assert!(scene.physics.is_none());
    }

    #[test]
    fn spawn_scene_builds_runtime_shapes_camera_and_background() {
        let document = bundled_document();
        let scene = document
            .as_scene_2d()
            .expect("minimal 2D document must contain a 2D scene");
        let mut world = World::new();
        world.insert_resource(Scene2DBatch::default());

        assert_eq!(spawn_scene(&mut world, scene), 5);
        assert_eq!(
            world
                .get_component_store::<Shape2D>()
                .expect("shape components")
                .dense
                .len(),
            5
        );
        assert_eq!(
            world
                .get_component_store::<Transform2D>()
                .expect("transform components")
                .dense
                .len(),
            5
        );

        let camera_entity = world
            .get_resource::<ActiveCamera2D>()
            .expect("active 2D camera")
            .0;
        let camera = world
            .get_component_store::<Camera2DComponent>()
            .unwrap()
            .get_component(camera_entity.index)
            .expect("camera component")
            .clone();
        match camera.0 {
            Camera2D::Orthographic { eye, zoom, .. } => {
                assert_eq!(eye.x, 0.0);
                assert_eq!(eye.y, 0.0);
                assert_eq!(zoom, 100.0);
            }
            other => panic!("expected an orthographic camera, got {other:?}"),
        }
        assert_eq!(
            world
                .get_resource::<Scene2DBatch>()
                .expect("scene batch")
                .background,
            Some([0.0, 0.0, 0.0, 1.0])
        );

        let mut extract = ignit::app::Extract2DSystem::new();
        let mut commands = ignit::ecs::Commands::new();
        ignit::ecs::System::run(&mut extract, &world, &mut commands);
        commands.flush(&mut world).unwrap();
        let batch = world.get_resource::<Scene2DBatch>().unwrap();
        assert_eq!(batch.stats.shapes, 5);
        assert_eq!(batch.stats.culled, 0);
        assert!(batch.stats.vertices > 0);
    }
}
