//! All-in-one Ignit example and template.
//!
//! A walkable procedural gallery demonstrating glTF and procedural assets, PBR
//! lighting, shadows, IBL, billboards and SDF text, the ECS-native UI and
//! notifications, physics 3D with a walkable character and physics room,
//! parent/child transform groups and named-slot attachments, spatial audio,
//! volumetrics, anti-aliasing, screen-space/planar reflections, and the
//! unified editor overlay. Run with `cargo run -p template_all_in_one` from the
//! repository root or `cargo run` from this directory.
use std::collections::HashMap;
use std::ffi::OsString;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::{Arc, Mutex};

use ignit::app::input::{GamepadButton, InputAxis, InputButton};
use ignit::app::{
    App, AppSettings, CursorToggle, LayerRenderer, Module, RenderLayer, RenderOverlayContext,
    UiSystem, sys_camera_controller, sys_ortho_dolly, touch_controls,
};
use ignit::audio::{
    AudioBusId, AudioEvent, AudioPlayRequest, AudioSource, AudioZone, AudioZoneAcoustics,
    AudioZoneShape, AudioZoneTrigger, AudioZoneTriggerMode, HrtfQuality, HrtfSettings,
    PlaybackSettings,
};
use ignit::billboard::{
    Billboard, BillboardMode, BillboardModule, SharedTextAtlas, Text, text_billboard_with_atlas,
};
use ignit::cgmath::{InnerSpace, Point3, Quaternion, Rad, Rotation3, Vector2, Vector3};
use ignit::debug_render::DebugModule;
use ignit::ecs::{Commands, ComponentAccess, Entity, Events, System, World};
use ignit::ecs_bridge::{
    ActiveCamera, ActiveCamera2D, Camera2DComponent, CameraDescriptor, CloudSettings,
    CursorGrabConfig, CursorGrabState, DeltaTime, EngineEvent, EngineEvents,
    EnvironmentDescriptorResource, ImportQueueResource, InputCapture, InputSnapshot,
    LightDescriptor, LightDirty, LocalTransform, ModelDescriptor, ModelDirty, ModelInstances,
    PlanarReflectionPlane, PlanarReflectionSettings, Position, Rotation, Shape2D, SkyClock, Slot,
    Slots, Transform2D, TransformInheritance, VolumetricQuality, VolumetricSettings,
    attach_to_slot,
};
use ignit::importer::{ImportTask, gltf::GltfImport};
#[cfg(not(any(target_os = "android", target_os = "ios")))]
use ignit::logging;
use ignit::logging::{error, info};
use ignit::particles::{
    ColorGradient, ColorStop, Curve, CurvePoint, EmitterShape, FloatRange, ParticleBillboardMode,
    ParticleBlendMode, ParticleBurst, ParticleCollider, ParticleDimension, ParticleEffect,
    ParticleEmission, ParticleEmitter, ParticleMaterial, ParticleModule,
};
use ignit::physics::{CollisionPhase, FixedStep, PhysicsPose3D, QueryFilter};
use ignit::physics_2d::{Collider2D, PhysicsModule2D, PhysicsWorld2D, RigidBody2D};
use ignit::physics_3d::{
    CharacterController3D, CharacterState3D, Collider3D, ColliderShape3D, CollisionEvent3D,
    JumpRequest3D, KinematicTarget3D, PhysicsAudioOcclusion, PhysicsDebug3D, PhysicsModule3D,
    PhysicsWorld3D, RigidBody3D, TeleportRequest3D,
};
use ignit::procgeo::scene::{SceneBuilder, SceneShape};
use ignit::procgeo::shapes::{box_, capsule, uv_sphere};
use ignit::renderer::{AntiAliasing, Camera2DUniform, Renderer2D};
use ignit::resources::WorldEnvironmentDescriptor;
use ignit::resources::{
    AlphaMode, FilterMode, GeneratedSkyParameters, MaterialShaderDescriptor, SamplingType,
    ShadowCaster, TextureDescriptor, TextureSize, Transform, VertexStageLayout,
};
use ignit::text::{DefaultFont, TextConfig};
use ignit::twod::{
    Camera2D, DEFAULT_SCENE_2D_PIXELS_PER_METER, DEFAULT_SCENE_2D_RATE_HZ, Scene2D, Scene2DBatch,
    Scene2DViewport, Vertex2D,
};
use ignit::ui::{UiFrameInput, UiInputState, UiKey};
use ignit::wgpu::TextureUsages;
use ignit::winit::keyboard::{KeyCode, PhysicalKey};

/// Cargo package name used as the window title.
pub const NAME: &str = env!("CARGO_PKG_NAME");

#[cfg(test)]
mod tests {
    use super::*;
    use ignit::physics_3d::PhysicsSystem3D;

    fn bundled_scene() -> SceneBuilder {
        ignit::scene_document::SceneDocument::from_ron(include_str!(
            "../Assets/Scenes/procgeo_demo.ron"
        ))
        .expect("bundled all-in-one scene must parse")
        .as_scene_3d()
        .cloned()
        .expect("bundled all-in-one scene must be a 3D scene")
    }

    #[test]
    fn procgeo_scene_parses() {
        let scene = bundled_scene();

        for label in ["Red Sphere", "R6 Pane Red", "Stair 01", "Pedestal"] {
            assert!(
                scene
                    .entities
                    .iter()
                    .any(|entity| entity.label.as_deref() == Some(label)),
                "scene is missing {label}"
            );
        }
    }

    #[test]
    fn bundled_scene_nests_the_2d_physics_showcase() {
        let document = ignit::scene_document::SceneDocument::from_ron(include_str!(
            "../Assets/Scenes/procgeo_demo.ron"
        ))
        .expect("bundled all-in-one scene must parse");
        let layer = document
            .layers
            .iter()
            .find(|layer| layer.path == "Scenes/physics_2d.ron")
            .expect("all-in-one 3D scene must nest the 2D physics scene");
        assert_eq!(layer.id, "physics_2d");
        assert!(layer.visible);
    }

    #[test]
    fn audio_demo_assets_decode() {
        let mut assets = ignit::audio::AudioAssets::new();
        let ambience = ignit::audio::AudioClipHandle::new("Audio/room_ambience.wav");
        let chime = ignit::audio::AudioClipHandle::new("Audio/room_enter.wav");
        let ping = ignit::audio::AudioClipHandle::new("Audio/hrtf_ping.wav");
        assets.preload(ambience.clone());
        assets.preload(chime.clone());
        assets.preload(ping.clone());

        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while assets.loaded_count() < 3 && std::time::Instant::now() < deadline {
            assets.poll();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }

        assert_eq!(
            assets.loaded_count(),
            3,
            "audio assets did not decode: ambience={:?} chime={:?} ping={:?}",
            assets.state(&ambience),
            assets.state(&chime),
            assets.state(&ping)
        );
    }

    #[test]
    #[ignore = "requires a working audio output device"]
    fn audio_demo_clip_plays() {
        let mut assets = ignit::audio::AudioAssets::new();
        let clip = ignit::audio::AudioClipHandle::new("Audio/room_ambience.wav");
        assets.preload(clip.clone());

        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !assets.state(&clip).is_loaded() && std::time::Instant::now() < deadline {
            assets.poll();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(assets.state(&clip).is_loaded(), "ambience did not decode");

        let mut engine = ignit::audio::AudioEngine::new(&ignit::audio::AudioSettings::default());
        assert!(engine.is_active(), "expected an active audio backend");
        engine.handle_event(
            ignit::audio::AudioEvent::Play(
                ignit::audio::AudioPlayRequest::new(clip)
                    .on_bus(ignit::audio::AudioBusId::Ambient)
                    .with_settings(
                        ignit::audio::PlaybackSettings::new()
                            .with_looping(true)
                            .with_volume(0.1)
                            .with_spatial(false),
                    ),
            ),
            &mut assets,
        );
        assert!(engine.diagnostics().active_voices >= 1);
    }

    #[test]
    fn aio_2d_scene_mode_spawns_simulates_and_cleans_up() {
        let mut world = World::new();
        world.insert_resource(Scene2DBatch::default());
        world.insert_resource(EngineEvents::default());
        world.insert_resource(CursorGrabState(true));
        world.insert_resource(DeltaTime(1.0 / 60.0));
        let scene = Scene2D {
            shapes: vec![ignit::twod::Scene2DShape {
                id: Some("falling".into()),
                shape: ignit::twod::Scene2DShapeKind::Rect,
                size: [1.0, 1.0],
                transform: ignit::twod::Scene2DTransform::from_translation([0.0, 3.0]),
                physics: Some(ignit::twod::Scene2DPhysics {
                    motion: ignit::twod::Scene2DMotion::Dynamic,
                    ..Default::default()
                }),
                ..Default::default()
            }],
            camera: Some(ignit::twod::Scene2DCamera::orthographic_at(
                [0.0, 0.0],
                64.0,
            )),
            physics: Some(ignit::twod::Scene2DPhysicsSettings::default()),
            background: Some([0.08, 0.09, 0.11, 1.0]),
            ..Default::default()
        };
        let mut system = Aio2DSceneSystem::default();
        system.spawn_scene(&mut world, &scene);
        assert!(system.active);
        assert_eq!(system.entities.len(), 1);
        assert!(system.camera.is_some());
        assert!(!world.get_resource::<CursorGrabState>().unwrap().0);
        assert_eq!(
            world.get_resource::<Scene2DBatch>().unwrap().background,
            Some([0.08, 0.09, 0.11, 1.0])
        );

        let shape_entity = system.entities[0];
        let start = world
            .get_component_store::<Transform2D>()
            .unwrap()
            .get_component(shape_entity.index)
            .unwrap()
            .position;
        let mut physics = ignit::physics_2d::PhysicsSystem2D::new();
        for _ in 0..30 {
            let mut commands = Commands::new();
            physics.run(&world, &mut commands);
            commands.flush(&mut world).unwrap();
        }
        let end = world
            .get_component_store::<Transform2D>()
            .unwrap()
            .get_component(shape_entity.index)
            .unwrap()
            .position;
        assert!(end.y < start.y - 0.1, "{start:?} -> {end:?}");

        world.insert_resource(UiInputState {
            keys_pressed: vec![UiKey::Tab],
            keys_down: vec![UiKey::Tab],
            ..Default::default()
        });
        system.run(&mut world);
        assert!(!system.active);
        assert!(system.entities.is_empty());
        assert!(
            world
                .get_resource::<Scene2DBatch>()
                .is_some_and(|batch| batch.background.is_none() && batch.batch.is_empty())
        );
        assert!(world.get_resource::<CursorGrabState>().unwrap().0);
    }

    #[test]
    fn aio_nested_2d_preview_uses_a_corner_viewport_and_restores_after_fullscreen() {
        let mut world = World::new();
        world.insert_resource(Scene2DBatch::default());
        world.insert_resource(EngineEvents::default());
        world.insert_resource(CursorGrabState(true));
        world.insert_resource(ignit::ecs_bridge::WindowSize(Vector2::new(1600, 900)));
        world.insert_resource(UiInputState::default());
        let scene = Scene2D {
            shapes: vec![ignit::twod::Scene2DShape {
                id: Some("nested".into()),
                shape: ignit::twod::Scene2DShapeKind::Rect,
                size: [1.0, 1.0],
                ..Default::default()
            }],
            camera: Some(ignit::twod::Scene2DCamera::orthographic_at(
                [0.0, 0.0],
                64.0,
            )),
            background: Some([0.12, 0.16, 0.2, 1.0]),
            ..Default::default()
        };
        let mut system = Aio2DSceneSystem {
            nested_loaded: true,
            nested_scene: Some(scene),
            ..Default::default()
        };
        system.run(&mut world);
        assert!(system.nested_active);
        assert!(!system.active);
        assert!(world.get_resource::<CursorGrabState>().unwrap().0);
        let viewport = *world.get_resource::<Scene2DViewport>().unwrap();
        assert!(!viewport.is_full());
        let [x, y, width, height] = viewport.resolve([0.0, 0.0, 1600.0, 900.0]);
        assert!(x > 800.0 && y > 400.0, "{x} {y}");
        assert!(width > 0.0 && height > 0.0);
        assert_eq!(
            world.get_resource::<Scene2DBatch>().unwrap().background,
            Some([0.12, 0.16, 0.2, 1.0])
        );

        // Tab expands the nested preview to fullscreen, and Tab again restores
        // the small corner preview in the 3D gallery.
        world.insert_resource(UiInputState {
            keys_pressed: vec![UiKey::Tab],
            keys_down: vec![UiKey::Tab],
            ..Default::default()
        });
        system.run(&mut world);
        assert!(system.active);
        assert!(!system.nested_active);
        assert!(world.get_resource::<Scene2DViewport>().unwrap().is_full());

        world.insert_resource(UiInputState::default());
        system.run(&mut world);
        world.insert_resource(UiInputState {
            keys_pressed: vec![UiKey::Tab],
            keys_down: vec![UiKey::Tab],
            ..Default::default()
        });
        system.run(&mut world);
        assert!(!system.active);
        assert!(system.nested_active);
        assert!(!world.get_resource::<Scene2DViewport>().unwrap().is_full());
        assert_eq!(
            world.get_resource::<Scene2DBatch>().unwrap().background,
            Some([0.12, 0.16, 0.2, 1.0])
        );
    }

    #[test]
    fn aio_2d_scene_mode_enters_active_editor_scene_when_hiding_editor() {
        let mut world = World::new();
        world.insert_resource(Scene2DBatch::default());
        world.insert_resource(EngineEvents::default());
        world.insert_resource(CursorGrabState(true));
        let scene = Scene2D {
            shapes: vec![ignit::twod::Scene2DShape {
                id: Some("box".into()),
                shape: ignit::twod::Scene2DShapeKind::Rect,
                size: [1.0, 1.0],
                ..Default::default()
            }],
            background: Some([0.2, 0.3, 0.4, 1.0]),
            ..Default::default()
        };
        let mut shell = ignit::editor::EditorShell::new();
        shell.open_document(
            Box::new(ignit::scene_document::Scene2DEditorDocument::new(scene)),
            None,
        );
        world.insert_resource(shell);
        let mut editor_state = ignit::editor_app::EditorAppState::default();
        editor_state.visible = false;
        world.insert_resource(editor_state);
        let mut system = Aio2DSceneSystem {
            was_editor_visible: true,
            ..Default::default()
        };
        system.run(&mut world);
        assert!(system.active);
        assert_eq!(system.entities.len(), 1);
        assert_eq!(
            world.get_resource::<Scene2DBatch>().unwrap().background,
            Some([0.2, 0.3, 0.4, 1.0])
        );

        world
            .get_resource_mut::<ignit::editor_app::EditorAppState>()
            .unwrap()
            .visible = true;
        system.run(&mut world);
        assert!(!system.active);
        assert!(system.entities.is_empty());
        assert!(
            world
                .get_resource::<Scene2DBatch>()
                .is_some_and(|batch| batch.background == Some([0.2, 0.3, 0.4, 1.0])),
            "reopening the editor on a 2D document keeps its authored 2D background"
        );
    }

    #[test]
    fn bundled_scene_places_gltf_models() {
        let scene = bundled_scene();

        let imports = scene.model_imports();
        let helmet = imports
            .iter()
            .find(|import| import.path == "Models/DamagedHelmet.glb")
            .expect("helmet import");
        assert_eq!(helmet.placements.len(), 2);
        assert_eq!(helmet.placements[0].position, Vector3::new(10.0, 2.2, 0.0));
        assert_eq!(helmet.placements[1].position, Vector3::new(20.0, 2.2, 0.0));

        for (path, position) in [
            ("Models/Fox-Survey.glb", Vector3::new(7.0, 0.0, 20.0)),
            ("Models/Fox-Walk.glb", Vector3::new(10.0, 0.0, 20.0)),
            ("Models/Fox-Run.glb", Vector3::new(13.0, 0.0, 20.0)),
        ] {
            let fox = imports
                .iter()
                .find(|import| import.path == path)
                .unwrap_or_else(|| panic!("missing {path}"));
            assert_eq!(fox.placements[0].position, position);
            assert_eq!(fox.placements[0].scale, Vector3::new(0.03, 0.03, 0.03));
        }
    }

    #[test]
    fn transparency_panes_form_a_fan() {
        let scene = bundled_scene();
        let pane = |name: &str| {
            scene
                .entities
                .iter()
                .find(|entity| entity.label.as_deref() == Some(name))
                .unwrap_or_else(|| panic!("scene is missing {name}"))
        };

        let red = pane("R6 Pane Red");
        let green = pane("R6 Pane Green");
        let blue = pane("R6 Pane Blue");

        // The centre pane faces the room entrance; the outer panes sit
        // closer to it and angle inward so their colours overlap.
        assert!(red.transform.position[0] < green.transform.position[0]);
        assert!(blue.transform.position[0] > green.transform.position[0]);
        assert!(red.transform.position[2] < green.transform.position[2]);
        assert!(blue.transform.position[2] < green.transform.position[2]);
        assert!(red.transform.rotation[2].abs() > 0.1);
        assert!(blue.transform.rotation[2].abs() > 0.1);
        assert!(green.transform.rotation[2].abs() < 1e-3);
    }

    #[test]
    fn bundled_scene_places_the_aa_stairs_in_room_seven() {
        let scene = bundled_scene();
        let stairs: Vec<_> = scene
            .entities
            .iter()
            .filter(|entity| {
                entity
                    .label
                    .as_deref()
                    .is_some_and(|label| label.starts_with("Stair "))
            })
            .collect();

        assert_eq!(stairs.len(), 14);
        for stair in stairs {
            assert!(
                (stair.transform.position[0] + 10.0).abs() < 1e-3,
                "{:?} is not in R7",
                stair.label
            );
            assert!(
                stair.transform.position[2] >= 18.0,
                "{:?} is outside R7",
                stair.label
            );
        }
    }

    #[test]
    fn only_room_shells_are_mirrored() {
        assert!(is_room_shell("R1 Back"));
        assert!(is_room_shell("R1 Right / R3 Left"));
        assert!(!is_room_shell("R6 Pane Red"));
        assert!(!is_room_shell("Stair 01"));
        assert!(!is_room_shell("Pedestal"));
        // The physics and groups rooms are authored directly in the second
        // row, so the mirroring pass must leave them alone.
        assert!(!is_room_shell("Physics Floor"));
        assert!(!is_room_shell("Physics Back"));
        assert!(!is_room_shell("Groups Back"));
        assert!(is_architecture_label("Groups Back"));
        assert!(is_architecture_label("Groups Right"));
        // R11 closes the first-row end of the hallway. It is already in the
        // first row, so mirroring it would duplicate the physics room.
        assert!(is_room_shell("R11 Back"));
        assert!(mirrors_into_second_row("R5 Right", 25.0));
        assert!(!mirrors_into_second_row("R11 Back", 30.0));
        assert!(!mirrors_into_second_row("R11 Right", 35.0));

        assert_eq!(second_row_room_name(-20.0), "R6");
        assert_eq!(second_row_room_name(-10.0), "R7");
        assert_eq!(second_row_room_name(0.0), "R8");
        assert_eq!(second_row_room_name(10.0), "R9");
        assert_eq!(second_row_room_name(20.0), "R10");
    }

    #[test]
    fn bundled_scene_has_one_gallery_floor() {
        let scene = bundled_scene();

        let floors: Vec<_> = scene
            .entities
            .iter()
            .filter(|entity| {
                entity
                    .label
                    .as_deref()
                    .is_some_and(|label| label.ends_with(" Floor"))
            })
            .collect();
        assert_eq!(floors.len(), 1, "expected exactly one floor plane");
        let floor = floors[0];
        assert_eq!(floor.label.as_deref(), Some("Gallery Floor"));
        assert_eq!(floor.transform.position, [15.0, 0.0, 10.0]);
        match &floor.shape {
            ignit::procgeo::scene::SceneShape::Plane { size, subdivisions } => {
                assert_eq!(*size, [80.0, 30.0]);
                assert_eq!(*subdivisions, 2);
            }
            other => panic!("gallery floor is not a plane: {other:?}"),
        }
    }

    #[test]
    fn custom_shader_room_is_labelled() {
        assert!(room_labels().iter().any(|(text, position, _)| {
            *text == "Custom Shader" && position.x == 0.0 && position.z == 14.75
        }));
    }

    #[test]
    fn animation_room_is_labelled() {
        assert!(room_labels().iter().any(|(text, position, _)| {
            *text == "Animation Gallery" && position.x == 10.0 && position.z == 14.75
        }));
    }

    #[test]
    fn all_in_one_label_is_centered_in_the_level() {
        let (_, position, mode) = room_labels()
            .into_iter()
            .find(|(text, _, _)| *text == "All-in-One")
            .expect("all-in-one label must exist");

        assert_eq!(position.x, 0.0);
        assert_eq!(position.z, HALLWAY_MIRROR_Z);
        assert_eq!(mode, BillboardMode::Full);
    }

    #[test]
    fn dds_showcase_uses_a_compressed_file() {
        let billboard = dds_showcase_billboard();
        let uses_dds = billboard.material.variables.iter().any(|variable| {
            matches!(
                variable,
                ignit::resources::VariableType::Texture { descriptor, .. }
                    if matches!(
                        descriptor.as_ref(),
                        TextureDescriptor::File { path, .. }
                            if path.to_string_lossy().ends_with(".dds")
                    )
            )
        });

        assert!(uses_dds, "DDS showcase must use a .dds texture file");
        assert_eq!(billboard.position, Point3::new(20.0, 5.0, 20.0));
        assert_eq!(billboard.mode, BillboardMode::YAxis);
    }

    #[test]
    fn bundled_dds_parses_as_bc1() {
        let bytes = include_bytes!("../Assets/Textures/ignit-bc1.dds");
        let image = ignit::resources::parse_dds(bytes).expect("bundled DDS must parse");

        assert_eq!((image.width, image.height), (256, 256));
        assert_eq!(image.format, ignit::wgpu::TextureFormat::Bc1RgbaUnormSrgb);
        assert_eq!(image.mip_levels, 1);
    }

    #[test]
    fn dds_room_is_labelled() {
        assert!(room_labels().iter().any(|(text, position, mode)| {
            *text == "DDS Textures"
                && position.x == 20.0
                && position.z == 14.75
                && *mode == BillboardMode::YAxis
        }));
    }

    #[test]
    fn physics_room_is_labelled() {
        assert!(room_labels().iter().any(|(text, position, _)| {
            *text == "Physics" && position.x == 30.0 && position.z == 14.75
        }));
    }

    #[test]
    fn groups_room_is_labelled() {
        assert!(room_labels().iter().any(|(text, position, _)| {
            *text == "Groups & Slots" && position.x == 50.0 && position.z == 14.75
        }));
    }

    #[test]
    fn bundled_scene_includes_the_groups_room_shells() {
        let scene = bundled_scene();
        assert_eq!(scene.groups.len(), 2);
        assert_eq!(scene.children_of("groups_orbit").len(), 2);
        assert_eq!(scene.children_of("groups_carrier").len(), 3);
        assert!(scene.world_transform("groups_orbit_gold").is_some());
        scene.validate_hierarchy().unwrap();

        for label in ["Groups Back", "Groups Right"] {
            let entity = scene
                .entities
                .iter()
                .find(|entity| entity.label.as_deref() == Some(label))
                .unwrap_or_else(|| panic!("scene is missing {label}"));
            assert!(
                is_architecture_label(label),
                "{label} must spawn colliders for the walkable room"
            );
            assert!(!mirrors_into_second_row(
                label,
                entity.transform.position[0]
            ));
        }
        let back = scene
            .entities
            .iter()
            .find(|entity| entity.label.as_deref() == Some("Groups Back"))
            .unwrap();
        let right = scene
            .entities
            .iter()
            .find(|entity| entity.label.as_deref() == Some("Groups Right"))
            .unwrap();
        assert_eq!(back.transform.position, [50.0, 5.0, 25.0]);
        assert_eq!(right.transform.position, [55.0, 5.0, 20.0]);
    }

    #[test]
    fn groups_showcase_propagates_hierarchy_and_slot_attachments() {
        let scene = bundled_scene();
        let mut world = World::new();
        let nodes = spawn_scene_document(&mut world, &scene);
        let showcase = configure_groups_showcase(&mut world, &nodes);
        ignit::ecs_bridge::propagate_transforms(&mut world);

        let position = |world: &World, entity: Entity| {
            world
                .get_component_store::<Position>()
                .and_then(|store| store.get_component(entity.index).copied())
                .expect("propagated world position")
                .0
        };
        let carrier_before = position(&world, showcase.carrier);
        let follower_before = position(&world, showcase._followers[0]);
        let orbit_child_before = position(&world, showcase._orbit_children[0]);

        world
            .attach_component(
                &showcase.carrier,
                LocalTransform(hierarchy_transform(
                    Vector3::new(carrier_before.x + 3.0, carrier_before.y, carrier_before.z),
                    identity_rotation(),
                )),
            )
            .unwrap();
        world
            .attach_component(
                &showcase.orbit,
                LocalTransform(hierarchy_transform(
                    Vector3::new(47.8, 2.6, 20.5),
                    Quaternion::from_axis_angle(
                        Vector3::unit_y(),
                        Rad(std::f32::consts::FRAC_PI_2),
                    ),
                )),
            )
            .unwrap();
        ignit::ecs_bridge::propagate_transforms(&mut world);

        let follower_after = position(&world, showcase._followers[0]);
        assert!((follower_after.x - (follower_before.x + 3.0)).abs() < 1e-3);
        assert!((follower_after.y - follower_before.y).abs() < 1e-3);
        let orbit_child_after = position(&world, showcase._orbit_children[0]);
        assert!(
            (orbit_child_after - orbit_child_before).magnitude() > 0.5,
            "orbit child did not rotate with its parent group"
        );
    }

    #[test]
    fn bundled_scene_includes_the_physics_room_shells() {
        let scene = bundled_scene();

        for label in ["Physics Back", "Physics Right"] {
            assert!(
                scene
                    .entities
                    .iter()
                    .any(|entity| entity.label.as_deref() == Some(label)),
                "scene is missing {label}"
            );
        }
    }

    #[test]
    fn particle_room_is_labelled_and_closed() {
        assert!(room_labels().iter().any(|(text, position, mode)| {
            *text == "Particles"
                && position.x == 40.0
                && position.z == 14.75
                && *mode == BillboardMode::YAxis
        }));
        let scene = bundled_scene();
        for label in [
            "Particles Back",
            "Particles Right",
            "Particle Torch Stand",
            "Particle Torch Bowl",
        ] {
            assert!(
                scene
                    .entities
                    .iter()
                    .any(|entity| entity.label.as_deref() == Some(label)),
                "scene is missing {label}"
            );
        }
        assert!(is_architecture_label("Particles Back"));
        assert!(is_architecture_label("Particles Right"));
    }

    #[test]
    fn particle_gallery_spawns_multiple_systems() {
        let effects = particle_exhibit_effects();
        assert_eq!(effects.len(), 5);
        assert!(
            effects
                .iter()
                .any(|effect| effect.material.blend_mode == ParticleBlendMode::Additive)
        );
        assert!(
            effects
                .iter()
                .any(|effect| effect.material.blend_mode == ParticleBlendMode::Alpha)
        );
        assert!(
            effects
                .iter()
                .any(|effect| !effect.emission.bursts.is_empty())
        );
        let snow = effects
            .iter()
            .find(|effect| effect.label == "Particle Gallery Snow")
            .expect("snow exhibit");
        assert_eq!(snow.material.blend_mode, ParticleBlendMode::Alpha);
        assert!(matches!(snow.shape, EmitterShape::Box { .. }));
        let fire = effects
            .iter()
            .find(|effect| effect.label == "Particle Gallery Torch Fire")
            .expect("torch fire exhibit");
        assert_eq!(fire.material.blend_mode, ParticleBlendMode::Additive);
        assert!(effects.iter().all(|effect| {
            effect.capacity > 0 && effect.dimension == ParticleDimension::Scene3D
        }));

        let mut world = World::new();
        let entities = spawn_particle_exhibit(&mut world);
        assert_eq!(entities.len(), 5);
        assert_eq!(
            world
                .get_component_store::<ParticleEmitter>()
                .expect("emitter store")
                .dense
                .len(),
            5
        );
    }

    #[test]
    fn empty_room_closes_the_first_row_end() {
        let scene = bundled_scene();

        for (label, position) in [
            ("R11 Back", [30.0, 5.0, -5.0]),
            ("R11 Right", [35.0, 5.0, 0.0]),
        ] {
            let room = scene
                .entities
                .iter()
                .find(|entity| entity.label.as_deref() == Some(label))
                .unwrap_or_else(|| panic!("scene is missing {label}"));
            assert_eq!(room.transform.position, position);
        }

        // The existing R5 wall and the hall-end wall complete the box.
        assert!(scene.entities.iter().any(|entity| {
            entity.label.as_deref() == Some("R5 Right")
                && entity.transform.position == [25.0, 5.0, 0.0]
        }));
    }

    fn model_instance_position(world: &World, entity: Entity) -> Vector3<f32> {
        let store = world
            .get_component_store::<ModelInstances>()
            .expect("model instances store");
        store
            .get_component(entity.index)
            .expect("model instances")
            .0
            .values()
            .next()
            .expect("model instance")
            .position
    }

    fn physics_gallery_world() -> (World, PhysicsGallery) {
        let scene = bundled_scene();
        let mut world = World::new();
        world.insert_resource(ignit::physics_3d::PhysicsWorld3D::new());
        world.insert_resource(DeltaTime(1.0 / 60.0));
        spawn_scene_colliders(&mut world, &scene);
        let player = spawn_player(&mut world, &scene);
        let gallery = spawn_physics_gallery(&mut world, &scene, player);
        (world, gallery)
    }

    #[test]
    fn physics_gallery_bodies_collapse_and_stay_in_the_room() {
        let (mut world, gallery) = physics_gallery_world();
        let top_crate = gallery.reset_bodies[5].0;
        let top_start = gallery.reset_bodies[5].1.position.y;

        let mut system = PhysicsSystem3D::new();
        for _ in 0..240 {
            let mut commands = Commands::new();
            system.run(&world, &mut commands);
            commands.flush(&mut world).expect("command flush");
        }

        let store = world
            .get_component_store::<Position>()
            .expect("position store");
        for (entity, _) in &gallery.reset_bodies {
            let y = store
                .get_component(entity.index)
                .expect("physics body position")
                .0
                .y;
            assert!(y > -1.0, "body fell through the room floor: {y}");
        }

        let top_end = store
            .get_component(top_crate.index)
            .expect("top crate position")
            .0
            .y;
        assert!(
            top_end < top_start - 1.0,
            "the leaning tower did not collapse: {top_start} -> {top_end}"
        );
    }

    #[test]
    fn physics_gallery_driver_updates_model_instances() {
        let (mut world, gallery) = physics_gallery_world();
        let top_crate = gallery.reset_bodies[5].0;
        let start = model_instance_position(&world, top_crate).y;

        let mut physics = PhysicsSystem3D::new();
        let mut driver = PhysicsGalleryDriver::new(gallery);
        for _ in 0..180 {
            let mut commands = Commands::new();
            physics.run(&world, &mut commands);
            commands.flush(&mut world).expect("physics flush");

            let mut commands = Commands::new();
            driver.run(&world, &mut commands);
            commands.flush(&mut world).expect("driver flush");
        }

        let end = model_instance_position(&world, top_crate).y;
        assert!(
            end < start - 1.0,
            "the driver did not move the rendered crate: {start} -> {end}"
        );
    }

    #[test]
    fn physics_gallery_resets_and_carries_the_rider() {
        let (mut world, gallery) = physics_gallery_world();
        let platform = gallery.platform;
        let rider = gallery.reset_bodies.last().expect("rider").0;
        let top_crate = gallery.reset_bodies[5].0;

        let mut physics = PhysicsSystem3D::new();
        let mut driver = PhysicsGalleryDriver::new(gallery);

        let mut frame = |world: &mut World| {
            let mut commands = Commands::new();
            physics.run(world, &mut commands);
            commands.flush(world).expect("physics flush");

            let mut commands = Commands::new();
            driver.run(world, &mut commands);
            commands.flush(world).expect("driver flush");
        };

        for _ in 0..414 {
            frame(&mut world);
        }

        {
            let positions = world.get_component_store::<Position>().expect("positions");
            let platform_pos = positions.get_component(platform.index).expect("platform").0;
            let rider_pos = positions.get_component(rider.index).expect("rider").0;
            assert!(
                (platform_pos.x - PHYSICS_ROOM_X).abs() > 0.5,
                "the kinematic platform did not move: {}",
                platform_pos.x
            );
            assert!(
                (rider_pos.x - platform_pos.x).abs() < 0.8,
                "the rider fell off the platform: rider {} platform {}",
                rider_pos.x,
                platform_pos.x
            );
            assert!(rider_pos.y > 1.0, "the rider sank: {}", rider_pos.y);
        }

        for _ in 0..16 {
            frame(&mut world);
        }

        let positions = world.get_component_store::<Position>().expect("positions");
        let top = positions
            .get_component(top_crate.index)
            .expect("top crate")
            .0;
        assert!(
            top.y > 2.5,
            "the reset did not rebuild the tower: {}",
            top.y
        );
    }

    #[test]
    fn player_movement_combines_wasd_and_arrow_keys() {
        let movement = |keys: &[KeyCode]| player_keyboard_movement(|key| keys.contains(&key));
        assert_eq!(movement(&[KeyCode::KeyW]), Vector2::new(1.0, 0.0));
        assert_eq!(movement(&[KeyCode::ArrowUp]), Vector2::new(1.0, 0.0));
        assert_eq!(
            movement(&[KeyCode::KeyW, KeyCode::ArrowUp]),
            Vector2::new(1.0, 0.0)
        );
        assert_eq!(
            movement(&[KeyCode::KeyS, KeyCode::ArrowDown]),
            Vector2::new(-1.0, 0.0)
        );
        assert_eq!(
            movement(&[KeyCode::KeyA, KeyCode::ArrowLeft]),
            Vector2::new(0.0, -1.0)
        );
        assert_eq!(
            movement(&[KeyCode::KeyD, KeyCode::ArrowRight]),
            Vector2::new(0.0, 1.0)
        );
        assert_eq!(
            movement(&[KeyCode::ArrowRight, KeyCode::ArrowDown]),
            Vector2::new(-1.0, 1.0)
        );
    }

    #[test]
    fn physics_sensor_chimes_when_the_player_enters() {
        let (mut world, gallery) = physics_gallery_world();
        world.insert_resource(Events::<AudioEvent>::default());
        world.insert_resource(Events::<CollisionEvent3D>::default());
        if let Some(mut events) = world.get_resource_mut::<Events<CollisionEvent3D>>() {
            events.send(CollisionEvent3D::new(
                gallery.trigger,
                gallery.player,
                CollisionPhase::Started,
                true,
            ));
        }
        let mut driver = PhysicsGalleryDriver::new(gallery);
        let mut commands = Commands::new();
        driver.run(&world, &mut commands);

        let audio_events = world.get_resource::<Events<AudioEvent>>().unwrap();
        assert_eq!(audio_events.len(), 1);
        assert!(matches!(
            audio_events.read().next(),
            Some(AudioEvent::Play(request)) if request.clip == ignit::audio::AudioClipHandle::new("Audio/room_enter.wav")
        ));
    }

    #[test]
    fn camera_mode_cycles_third_first_freecam() {
        assert_eq!(
            AioCameraMode::ThirdPerson.next(),
            AioCameraMode::FirstPerson
        );
        assert_eq!(AioCameraMode::FirstPerson.next(), AioCameraMode::Freecam);
        assert_eq!(AioCameraMode::Freecam.next(), AioCameraMode::ThirdPerson);
    }

    #[test]
    fn third_person_camera_pulls_in_on_obstruction() {
        let look = Rotation::identity();
        let player = Point3::new(0.0, PLAYER_CENTER_Y, 0.0);
        let open = third_person_camera_position(player, look, THIRD_PERSON_DISTANCE, None);
        let blocked = third_person_camera_position(player, look, THIRD_PERSON_DISTANCE, Some(1.5));
        assert!((open - player).magnitude() > (blocked - player).magnitude() + 1.0);
    }

    fn controller_world(input: ignit::app::input::InputState) -> (World, Entity, Entity) {
        let mut world = World::new();
        let camera =
            world.spawn_bundle((Position(Point3::new(0.0, 7.0, 0.0)), Rotation::identity()));
        let player = world.spawn_bundle((
            Position(Point3::new(PLAYER_SPAWN_X, PLAYER_CENTER_Y, PLAYER_SPAWN_Z)),
            Rotation::identity(),
        ));
        world.insert_resource(ActiveCamera(camera));
        world.insert_resource(DeltaTime(1.0 / 60.0));
        world.insert_resource(CursorGrabState(false));
        world.insert_resource(InputCapture::default());
        world.insert_resource(InputSnapshot(input));
        (world, camera, player)
    }

    fn step_controller(world: &mut World, controller: &mut AioPlayerController) {
        let mut commands = Commands::new();
        controller.run(world, &mut commands);
        commands.flush(world).expect("controller commands");
    }

    fn camera_rotation(world: &World, camera: Entity) -> Rotation {
        *world
            .get_component_store::<Rotation>()
            .expect("rotation store")
            .get_component(camera.index)
            .expect("camera rotation")
    }

    #[test]
    fn aio_controller_gamepad_right_stick_rotates_camera() {
        use ignit::app::input::{InputEvent, InputState};

        let mut input = InputState::new();
        input.handle_event(InputEvent::GamepadAxis {
            gamepad_id: 0,
            axis: InputAxis::GamepadRightStick,
            delta: Vector2::new(1.0, 0.0),
        });
        let (mut world, camera, player) = controller_world(input);
        let mut controller = AioPlayerController::new(
            player,
            camera,
            AioCameraMode::ThirdPerson,
            Rotation::identity(),
        );

        step_controller(&mut world, &mut controller);

        let rotation = camera_rotation(&world, camera);
        assert!(
            (rotation.0 * Vector3::unit_x() - Vector3::unit_x()).magnitude() > 1.0e-3,
            "right stick did not rotate the camera"
        );
    }

    #[test]
    fn aio_controller_touch_look_rotates_camera() {
        use ignit::app::input::{InputEvent, InputState};
        use ignit::winit::dpi::{PhysicalPosition, PhysicalSize};
        use ignit::winit::event::{DeviceId, Force, TouchPhase};

        let mut input = InputState::new();
        input.surface_resize(PhysicalSize::new(1000, 800));
        input.handle_event(InputEvent::Touch {
            device_id: DeviceId::dummy(),
            phase: TouchPhase::Started,
            location: PhysicalPosition::new(700.0, 400.0),
            id: 2,
            force: Some(Force::Normalized(1.0)),
        });
        input.handle_event(InputEvent::Touch {
            device_id: DeviceId::dummy(),
            phase: TouchPhase::Moved,
            location: PhysicalPosition::new(750.0, 430.0),
            id: 2,
            force: Some(Force::Normalized(1.0)),
        });
        let (mut world, camera, player) = controller_world(input);
        let mut controller = AioPlayerController::new(
            player,
            camera,
            AioCameraMode::ThirdPerson,
            Rotation::identity(),
        );

        step_controller(&mut world, &mut controller);

        let (forward, _, _) = camera_rotation(&world, camera).forward_right_up();
        assert!(
            (forward - Vector3::unit_x()).magnitude() > 1.0e-3,
            "touch look drag did not rotate the camera"
        );
    }

    #[test]
    fn aio_controller_gamepad_left_stick_moves_player() {
        use ignit::app::input::{GamepadAxisComponent, InputEvent, InputState};

        let mut input = InputState::new();
        input.handle_event(InputEvent::GamepadAxisValue {
            gamepad_id: 0,
            axis: InputAxis::GamepadLeftStick,
            component: GamepadAxisComponent::Y,
            value: 1.0,
        });
        let (mut world, camera, player) = controller_world(input);
        let mut controller = AioPlayerController::new(
            player,
            camera,
            AioCameraMode::ThirdPerson,
            Rotation::identity(),
        );

        step_controller(&mut world, &mut controller);

        let controller = world
            .get_component_store::<CharacterController3D>()
            .expect("character controller store")
            .get_component(player.index)
            .expect("player controller")
            .desired_velocity;
        assert!(
            controller.magnitude() > 1.0e-3,
            "left stick did not move the player: {controller:?}"
        );
    }

    #[test]
    fn aio_controller_gamepad_left_stick_moves_player_in_physics() {
        use ignit::app::input::{GamepadAxisComponent, InputEvent, InputState};

        let scene = bundled_scene();
        let mut world = World::new();
        world.insert_resource(PhysicsWorld3D::new());
        world.insert_resource(DeltaTime(1.0 / 60.0));
        world.insert_resource(CursorGrabState(false));
        world.insert_resource(InputCapture::default());
        spawn_scene_colliders(&mut world, &scene);
        let player = spawn_player(&mut world, &scene);
        let camera =
            world.spawn_bundle((Position(Point3::new(0.0, 7.0, 0.0)), Rotation::identity()));
        world.insert_resource(ActiveCamera(camera));

        let mut input = InputState::new();
        input.handle_event(InputEvent::GamepadAxisValue {
            gamepad_id: 0,
            axis: InputAxis::GamepadLeftStick,
            component: GamepadAxisComponent::Y,
            value: 1.0,
        });
        world.insert_resource(InputSnapshot(input));

        let start = world
            .get_component_store::<Position>()
            .expect("position store")
            .get_component(player.index)
            .expect("player position")
            .0;

        let mut physics = PhysicsSystem3D::new();
        let mut controller = AioPlayerController::new(
            player,
            camera,
            AioCameraMode::ThirdPerson,
            Rotation::identity(),
        );
        for _ in 0..30 {
            let mut commands = Commands::new();
            physics.run(&world, &mut commands);
            commands.flush(&mut world).expect("physics flush");
            let snapshot = world
                .get_resource_mut::<InputSnapshot>()
                .unwrap()
                .0
                .take_snapshot();
            world.insert_resource(InputSnapshot(snapshot));
            let mut commands = Commands::new();
            controller.run(&world, &mut commands);
            commands.flush(&mut world).expect("controller flush");
        }

        let end = world
            .get_component_store::<Position>()
            .expect("position store")
            .get_component(player.index)
            .expect("player position")
            .0;
        assert!(
            (end - start).magnitude() > 0.2,
            "left stick did not move the player: {start:?} -> {end:?}"
        );
    }

    #[test]
    fn freecam_gamepad_left_stick_moves_camera() {
        use ignit::app::input::{GamepadAxisComponent, InputEvent, InputState};

        let mut world = World::new();
        let camera = world.spawn_bundle((
            CameraDescriptor::default(),
            Position(Point3::new(0.0, 0.0, 0.0)),
            Rotation::identity(),
        ));
        world.insert_resource(ActiveCamera(camera));
        world.insert_resource(DeltaTime(1.0 / 60.0));
        world.insert_resource(CursorGrabState(true));
        world.insert_resource(InputCapture::default());
        let mut input = InputState::new();
        input.handle_event(InputEvent::GamepadAxisValue {
            gamepad_id: 0,
            axis: InputAxis::GamepadLeftStick,
            component: GamepadAxisComponent::Y,
            value: 1.0,
        });
        world.insert_resource(InputSnapshot(input));

        let mut system = sys_camera_controller();
        for _ in 0..30 {
            let mut commands = Commands::new();
            system.run(&world, &mut commands);
            commands.flush(&mut world).expect("camera commands");
            let snapshot = world
                .get_resource_mut::<InputSnapshot>()
                .unwrap()
                .0
                .take_snapshot();
            world.insert_resource(InputSnapshot(snapshot));
        }

        let end = world
            .get_component_store::<Position>()
            .expect("position store")
            .get_component(camera.index)
            .expect("camera position")
            .0;
        assert!(
            (end - Point3::new(0.0, 0.0, 0.0)).magnitude() > 0.2,
            "left stick did not move the free camera: {end:?}"
        );
    }

    #[test]
    fn aio_controller_jumps_with_gamepad_b_not_x() {
        use ignit::app::input::{InputEvent, InputState};

        let mut b_input = InputState::new();
        b_input.handle_event(InputEvent::GamepadButton {
            gamepad_id: 0,
            button: GamepadButton::East,
            pressed: true,
        });
        let (mut world, camera, player) = controller_world(b_input);
        let mut controller = AioPlayerController::new(
            player,
            camera,
            AioCameraMode::ThirdPerson,
            Rotation::identity(),
        );
        step_controller(&mut world, &mut controller);
        assert!(controller.jump_was_pressed);
        assert!(
            world
                .get_component_store::<JumpRequest3D>()
                .is_some_and(|store| store.get_component(player.index).is_some()),
            "B should trigger a jump"
        );

        let mut x_input = InputState::new();
        x_input.handle_event(InputEvent::GamepadButton {
            gamepad_id: 0,
            button: GamepadButton::West,
            pressed: true,
        });
        let (mut world, camera, player) = controller_world(x_input);
        let mut controller = AioPlayerController::new(
            player,
            camera,
            AioCameraMode::ThirdPerson,
            Rotation::identity(),
        );
        step_controller(&mut world, &mut controller);
        assert!(!controller.jump_was_pressed, "X must not trigger a jump");
        assert!(
            world
                .get_component_store::<JumpRequest3D>()
                .is_none_or(|store| store.get_component(player.index).is_none()),
            "X must not attach a jump request"
        );
    }

    #[test]
    fn gallery_colliders_block_the_player_at_the_hall_end_wall() {
        let scene = bundled_scene();
        let mut world = World::new();
        world.insert_resource(PhysicsWorld3D::new());
        world.insert_resource(DeltaTime(1.0 / 60.0));
        spawn_scene_colliders(&mut world, &scene);
        let player = spawn_player(&mut world, &scene);
        if let Some(store) = world.get_component_store_mut::<CharacterController3D>() {
            let controller = store
                .get_mut_store()
                .get_component_mut(player.index)
                .expect("player controller");
            controller.desired_velocity = Vector3::new(5.0, 0.0, 0.0);
        }

        let mut physics = PhysicsSystem3D::new();
        for _ in 0..720 {
            let mut commands = Commands::new();
            physics.run(&world, &mut commands);
            commands.flush(&mut world).expect("physics flush");
        }

        let position = world
            .get_component_store::<Position>()
            .and_then(|store| store.get_component(player.index).copied())
            .expect("player position")
            .0;
        assert!(
            (position.y - PLAYER_CENTER_Y).abs() < 0.15,
            "player left the gallery floor: y={}",
            position.y
        );
        assert!(
            position.x > 54.0 && position.x < 54.95,
            "player was not stopped by the hall end wall: x={}",
            position.x
        );
    }

    #[test]
    fn bundled_scene_includes_the_transparency_panes() {
        let scene = bundled_scene();

        for (label, material) in [
            ("R6 Pane Red", "pane_red"),
            ("R6 Pane Green", "pane_green"),
            ("R6 Pane Blue", "pane_blue"),
        ] {
            let pane = scene
                .entities
                .iter()
                .find(|entity| entity.label.as_deref() == Some(label))
                .unwrap_or_else(|| panic!("bundled scene is missing {label}"));
            assert_eq!(pane.material, material);
            assert!(
                scene.materials.contains_key(material),
                "bundled scene is missing the {material} material"
            );
        }
    }
}

/// The two room rows face this central hallway. The second row's shells are
/// placed at `2 * HALLWAY_MIRROR_Z - z`, leaving the corridor between them.
const HALLWAY_MIRROR_Z: f32 = 10.0;

/// Shared style for the floating room labels. Every label uses the same font
/// size and colours, so one atlas and one material serve the whole group.
///
/// Room labels are read from the hallway, roughly 6-20 m away, but the camera
/// can walk right up to them. 128 px glyphs in a 1024x1024 atlas (4 MiB) keep
/// the SDF crisp at close range. The distance field uses a tight spread, so
/// the atlas still builds quickly on the worker thread. The previous
/// 64 px/512 setup was cheaper but visibly pixelated up close.
const LABEL_FONT_SIZE: f32 = 128.0;
const LABEL_ATLAS_SIZE: u32 = 1024;
const LABEL_WORLD_SCALE: f32 = 0.00225;
const LABEL_COLOR: [f32; 4] = [1.0, 1.0, 1.0, 1.0];
const LABEL_BACKGROUND: [f32; 4] = [0.025, 0.035, 0.07, 0.55];

/// Room shells are the floor, back wall and side walls; their contents are
/// deliberately *not* mirrored. The first row has R1-R5, while the second row
/// owns R6-R10 and therefore gets only fresh, empty shells.
fn is_room_shell(label: &str) -> bool {
    label.starts_with('R')
        && [" Floor", " Back", " Left", " Right"]
            .iter()
            .any(|suffix| label.contains(suffix))
}

/// Whether a first-row room shell belongs to the mirrored second row.
///
/// The mirror pass generates R6-R10 from R1-R5. `R5 Right` at x = 25 is the
/// last shared wall and must be mirrored to close R10 and the physics room;
/// everything further along +X (the empty R11 and the physics gallery) is
/// already authored in place.
fn mirrors_into_second_row(label: &str, x: f32) -> bool {
    is_room_shell(label) && x <= 25.0
}

fn second_row_room_name(x: f32) -> &'static str {
    match x.round() as i32 {
        -25 | -20 => "R6",
        -15 => "R6/R7",
        -10 => "R7",
        -5 => "R7/R8",
        0 => "R8",
        5 => "R8/R9",
        10 => "R9",
        15 => "R9/R10",
        20 | 25 => "R10",
        _ => "R?",
    }
}

fn room_shell_kind(label: &str) -> &'static str {
    if label.contains("Floor") {
        "Floor"
    } else if label.contains("Back") {
        "Back"
    } else {
        "Wall"
    }
}

/// Floating room labels, as authored positions and orientations.
fn room_labels() -> [(&'static str, Point3<f32>, BillboardMode); 15] {
    [
        (
            "Metallic Materials",
            Point3::new(-20.0, 6.4, 5.25),
            BillboardMode::YAxis,
        ),
        (
            "Matte Materials",
            Point3::new(-10.0, 6.4, 5.25),
            BillboardMode::YAxis,
        ),
        (
            "Moving Spot",
            Point3::new(0.0, 6.4, 5.25),
            BillboardMode::YAxis,
        ),
        (
            "Helmet Gallery",
            Point3::new(10.0, 6.4, 5.25),
            BillboardMode::YAxis,
        ),
        (
            "Colored Helmet",
            Point3::new(20.0, 6.4, 5.25),
            BillboardMode::YAxis,
        ),
        (
            "Transparency",
            Point3::new(-20.0, 6.4, 14.75),
            BillboardMode::YAxis,
        ),
        (
            "Anti-Aliasing",
            Point3::new(-10.0, 6.4, 14.75),
            BillboardMode::YAxis,
        ),
        (
            "Custom Shader",
            Point3::new(0.0, 6.4, 14.75),
            BillboardMode::YAxis,
        ),
        (
            "Animation Gallery",
            Point3::new(10.0, 6.4, 14.75),
            BillboardMode::YAxis,
        ),
        (
            "DDS Textures",
            Point3::new(20.0, 6.4, 14.75),
            BillboardMode::YAxis,
        ),
        (
            "Physics",
            Point3::new(30.0, 6.4, 14.75),
            BillboardMode::YAxis,
        ),
        (
            "Particles",
            Point3::new(40.0, 6.4, 14.75),
            BillboardMode::YAxis,
        ),
        (
            "Groups & Slots",
            Point3::new(50.0, 6.4, 14.75),
            BillboardMode::YAxis,
        ),
        ("Audio", Point3::new(30.0, 6.4, 5.25), BillboardMode::YAxis),
        // The level name sits on the hallway centreline, midway between the
        // two room rows, so it stays centred in the level.
        (
            "All-in-One",
            Point3::new(0.0, 7.6, HALLWAY_MIRROR_Z),
            BillboardMode::Full,
        ),
    ]
}

fn build_text_label(
    font: &mut ignit::text::FontData,
    atlas: &SharedTextAtlas,
    text: &str,
    position: Point3<f32>,
    mode: BillboardMode,
) -> (Text, Billboard) {
    let label = text_billboard_with_atlas(
        text,
        font,
        &TextConfig {
            font_size: LABEL_FONT_SIZE,
            color: LABEL_COLOR,
            atlas_size: LABEL_ATLAS_SIZE,
            ..Default::default()
        },
        atlas,
        LABEL_WORLD_SCALE,
        None,
        Some(LABEL_BACKGROUND),
        AlphaMode::Blend,
    )
    .with_position(position)
    .with_mode(mode);
    let text = Text::new(text)
        .with_font_size(LABEL_FONT_SIZE)
        .with_color(LABEL_COLOR)
        .with_background(Some(LABEL_BACKGROUND))
        .with_world_scale(LABEL_WORLD_SCALE)
        .with_atlas_size(LABEL_ATLAS_SIZE)
        .with_alpha_mode(AlphaMode::Blend)
        .with_shared_atlas(atlas.clone());
    (text, label)
}

/// Builds the full label group, including the shared SDF atlas.
///
/// This is expensive enough to trip Android's ANR watchdog when run during
/// startup, so callers must invoke it on a worker thread.
fn build_room_labels() -> Vec<(Text, Billboard)> {
    let labels = room_labels();
    let mut font = DefaultFont::load();
    let shared_atlas = SharedTextAtlas::build_with_atlas_size(
        &mut font,
        LABEL_FONT_SIZE,
        LABEL_ATLAS_SIZE,
        labels.iter().map(|(text, _, _)| *text),
    );
    labels
        .into_iter()
        .map(|(text, position, mode)| {
            build_text_label(&mut font, &shared_atlas, text, position, mode)
        })
        .collect()
}

/// A billboard sign that exercises the block-compressed DDS path.
///
/// It sits in R10, the empty room at the end of the second-row gallery (next to
/// the Animation Gallery and the Physics room). The matching "DDS Textures"
/// room label comes from [`room_labels`]. On adapters without
/// `TEXTURE_COMPRESSION_BC` the material realization substitutes a neutral 1x1
/// texture, so the sign stays visible instead of dropping the billboard.
fn dds_showcase_billboard() -> Billboard {
    Billboard::unlit_textured(
        Vector2::new(3.0, 3.0),
        TextureDescriptor::File {
            path: OsString::from("Textures/ignit-bc1.dds"),
            usages: TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
        },
        [1.0, 1.0, 1.0, 1.0],
        AlphaMode::Opaque,
    )
    .with_position(Point3::new(20.0, 5.0, 20.0))
    .with_mode(BillboardMode::YAxis)
}

// ── Particle gallery (second row, x: 35 to 45) ───────────────────────

/// Wraps raw RGBA pixel data in a linearly filtered particle texture descriptor.
fn particle_texture_descriptor(pixels: Vec<u8>, size: u32) -> TextureDescriptor {
    TextureDescriptor::Data {
        pixels,
        size: TextureSize {
            width: size,
            height: size,
            ..Default::default()
        },
        usages: TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
        format: ignit::wgpu::TextureFormat::Rgba8UnormSrgb,
        texture_dimension: ignit::wgpu::TextureDimension::D2,
        texture_view_dimension: ignit::wgpu::TextureViewDimension::D2,
        filter_mode: FilterMode::linear(),
    }
}

/// Generates a soft radial sprite for the particle gallery without an asset file.
fn particle_sprite_texture() -> TextureDescriptor {
    const SIZE: u32 = 64;
    let mut pixels = Vec::with_capacity((SIZE * SIZE * 4) as usize);
    let center = (SIZE as f32 - 1.0) * 0.5;
    let radius = SIZE as f32 * 0.5;
    for y in 0..SIZE {
        for x in 0..SIZE {
            let dx = (x as f32 - center) / radius;
            let dy = (y as f32 - center) / radius;
            let distance = (dx * dx + dy * dy).sqrt();
            let alpha = (1.0 - distance).clamp(0.0, 1.0);
            let alpha = alpha * alpha * (3.0 - 2.0 * alpha);
            let alpha = (alpha * 255.0).round() as u8;
            pixels.extend_from_slice(&[255, 255, 255, alpha]);
        }
    }

    particle_texture_descriptor(pixels, SIZE)
}

fn segment_distance(point: (f32, f32), start: (f32, f32), end: (f32, f32)) -> f32 {
    let vx = end.0 - start.0;
    let vy = end.1 - start.1;
    let length_sq = vx * vx + vy * vy;
    let t = if length_sq <= 1.0e-8 {
        0.0
    } else {
        (((point.0 - start.0) * vx + (point.1 - start.1) * vy) / length_sq).clamp(0.0, 1.0)
    };
    let dx = point.0 - (start.0 + vx * t);
    let dy = point.1 - (start.1 + vy * t);
    (dx * dx + dy * dy).sqrt()
}

/// Generates a crisp six-armed snowflake sprite with side branches.
fn snowflake_texture() -> TextureDescriptor {
    const SIZE: u32 = 96;
    let mut pixels = Vec::with_capacity((SIZE * SIZE * 4) as usize);
    let half = SIZE as f32 * 0.5;
    let line_width = 0.047;
    let antialias = 1.5 / half;

    for y in 0..SIZE {
        for x in 0..SIZE {
            let px = (x as f32 + 0.5 - half) / half;
            let py = (y as f32 + 0.5 - half) / half;
            let mut distance = ((px * px + py * py).sqrt() - 0.11).max(0.0);

            for arm in 0..6 {
                let angle = arm as f32 * std::f32::consts::FRAC_PI_3;
                let (sin, cos) = angle.sin_cos();
                let rx = px * cos + py * sin;
                let ry = -px * sin + py * cos;
                let point = (rx, ry);
                distance = distance.min(segment_distance(point, (0.0, 0.0), (0.84, 0.0)));
                for (radius, length) in [(0.34, 0.23), (0.53, 0.18), (0.70, 0.12)] {
                    let bx = radius + length * 0.5;
                    let by = length * 0.866_025_4;
                    distance = distance.min(segment_distance(point, (radius, 0.0), (bx, by)));
                    distance = distance.min(segment_distance(point, (radius, 0.0), (bx, -by)));
                }
            }

            let edge = line_width + antialias;
            let inner = (line_width - antialias).max(0.0);
            let alpha = ((edge - distance) / (edge - inner).max(1.0e-5)).clamp(0.0, 1.0);
            let alpha = alpha * alpha * (3.0 - 2.0 * alpha);
            let alpha = (alpha * 255.0).round() as u8;
            pixels.extend_from_slice(&[255, 255, 255, alpha]);
        }
    }

    particle_texture_descriptor(pixels, SIZE)
}

/// Generates a tapered flame silhouette, with the tip at texture V = 1.
fn flame_texture() -> TextureDescriptor {
    const SIZE: u32 = 64;
    let mut pixels = Vec::with_capacity((SIZE * SIZE * 4) as usize);
    for y in 0..SIZE {
        // The particle vertex shader maps world-up to V = 1, which samples the
        // bottom row of the uploaded texture. Row 0 is the wide base and the
        // last row is the flame tip.
        let v = y as f32 / (SIZE as f32 - 1.0);
        let body = (v * 4.0 + 0.65).clamp(0.0, 1.0);
        let width = 0.64 * (1.0 - v).max(0.0).powf(0.58) * body;
        for x in 0..SIZE {
            let nx = (x as f32 + 0.5 - SIZE as f32 * 0.5) / (SIZE as f32 * 0.5);
            let radial = if width <= 1.0e-4 {
                2.0
            } else {
                nx.abs() / width
            };
            let alpha = (1.0 - radial).clamp(0.0, 1.0).powf(0.55);
            let alpha = (alpha * 255.0).round() as u8;
            pixels.extend_from_slice(&[255, 255, 255, alpha]);
        }
    }

    particle_texture_descriptor(pixels, SIZE)
}

/// Builds the five particle exhibits in the new second-row gallery room.
fn particle_exhibit_effects() -> [ParticleEffect; 5] {
    let sprite = particle_sprite_texture();

    let embers = ParticleEffect {
        label: "Particle Gallery Embers".into(),
        capacity: 1536,
        material: ParticleMaterial {
            texture: sprite.clone(),
            blend_mode: ParticleBlendMode::Additive,
            ..Default::default()
        },
        dimension: ParticleDimension::Scene3D,
        shape: EmitterShape::Sphere { radius: 0.35 },
        emission: ParticleEmission {
            rate: 110.0,
            ..Default::default()
        },
        lifetime: FloatRange::new(1.4, 2.8),
        speed: FloatRange::new(1.4, 3.1),
        size: FloatRange::new(0.07, 0.16),
        velocity_direction: Vector3::new(0.0, 1.0, 0.0),
        velocity_spread: 0.55,
        size_over_lifetime: Curve::linear(1.0, 0.35),
        color_over_lifetime: ColorGradient::new(vec![
            ColorStop {
                time: 0.0,
                color: [1.0, 0.92, 0.62, 1.0],
            },
            ColorStop {
                time: 0.35,
                color: [1.0, 0.45, 0.12, 0.9],
            },
            ColorStop {
                time: 1.0,
                color: [0.45, 0.06, 0.02, 0.0],
            },
        ]),
        acceleration: Vector3::new(0.0, -2.8, 0.0),
        drag: 0.12,
        turbulence: 0.65,
        turbulence_frequency: 1.6,
        colliders: vec![ParticleCollider::Plane {
            point: Vector3::new(40.0, 0.0, 20.0),
            normal: Vector3::new(0.0, 1.0, 0.0),
            restitution: 0.4,
            friction: 0.2,
        }],
        billboard: ParticleBillboardMode::CameraFacing,
        seed: 0xA10_0001,
        ..Default::default()
    };

    let mist = ParticleEffect {
        label: "Particle Gallery Mist".into(),
        capacity: 512,
        material: ParticleMaterial {
            texture: sprite.clone(),
            blend_mode: ParticleBlendMode::Alpha,
            ..Default::default()
        },
        dimension: ParticleDimension::Scene3D,
        shape: EmitterShape::Sphere { radius: 0.8 },
        emission: ParticleEmission {
            rate: 26.0,
            ..Default::default()
        },
        lifetime: FloatRange::new(3.2, 5.2),
        speed: FloatRange::new(0.15, 0.45),
        size: FloatRange::new(0.35, 0.65),
        velocity_direction: Vector3::new(0.15, 1.0, 0.05),
        velocity_spread: 0.9,
        size_over_lifetime: Curve::new(vec![
            CurvePoint {
                time: 0.0,
                value: 0.5,
            },
            CurvePoint {
                time: 0.35,
                value: 1.0,
            },
            CurvePoint {
                time: 1.0,
                value: 1.45,
            },
        ]),
        color_over_lifetime: ColorGradient::new(vec![
            ColorStop {
                time: 0.0,
                color: [0.72, 0.84, 1.0, 0.0],
            },
            ColorStop {
                time: 0.18,
                color: [0.72, 0.84, 1.0, 0.75],
            },
            ColorStop {
                time: 1.0,
                color: [0.5, 0.6, 0.8, 0.0],
            },
        ]),
        acceleration: Vector3::new(0.0, 0.16, 0.0),
        wind: Vector3::new(0.14, 0.0, 0.06),
        drag: 0.22,
        turbulence: 0.35,
        turbulence_frequency: 0.8,
        billboard: ParticleBillboardMode::YAxis,
        seed: 0xA10_0002,
        ..Default::default()
    };

    let plasma = ParticleEffect {
        label: "Particle Gallery Plasma".into(),
        capacity: 768,
        material: ParticleMaterial {
            texture: sprite,
            blend_mode: ParticleBlendMode::Additive,
            ..Default::default()
        },
        dimension: ParticleDimension::Scene3D,
        shape: EmitterShape::Sphere { radius: 0.4 },
        emission: ParticleEmission {
            rate: 16.0,
            bursts: vec![
                ParticleBurst {
                    time: 0.0,
                    count: 80,
                },
                ParticleBurst {
                    time: 2.0,
                    count: 80,
                },
            ],
            duration: Some(4.0),
            looping: true,
            start_delay: 0.0,
        },
        lifetime: FloatRange::new(0.8, 1.6),
        speed: FloatRange::new(0.9, 2.2),
        size: FloatRange::new(0.05, 0.12),
        velocity_direction: Vector3::new(0.0, 1.0, 0.0),
        velocity_spread: 2.8,
        size_over_lifetime: Curve::linear(1.0, 0.4),
        color_over_lifetime: ColorGradient::linear([0.65, 0.95, 1.0, 1.0], [0.12, 0.24, 0.85, 0.0]),
        acceleration: Vector3::new(0.0, 0.25, 0.0),
        drag: 0.5,
        turbulence: 0.4,
        billboard: ParticleBillboardMode::Stretched,
        stretch_scale: 0.22,
        seed: 0xA10_0003,
        ..Default::default()
    };

    let snow = ParticleEffect {
        label: "Particle Gallery Snow".into(),
        capacity: 1200,
        material: ParticleMaterial {
            texture: snowflake_texture(),
            blend_mode: ParticleBlendMode::Alpha,
            tint: [0.86, 0.94, 1.0, 0.96],
            lit: false,
        },
        dimension: ParticleDimension::Scene3D,
        shape: EmitterShape::Box {
            half_extents: Vector3::new(4.0, 0.3, 4.0),
        },
        emission: ParticleEmission {
            rate: 75.0,
            ..Default::default()
        },
        lifetime: FloatRange::new(7.2, 9.0),
        speed: FloatRange::new(0.45, 0.9),
        size: FloatRange::new(0.16, 0.28),
        rotation: FloatRange::new(0.0, std::f32::consts::TAU),
        angular_velocity: FloatRange::new(-0.35, 0.35),
        velocity_direction: Vector3::new(0.0, -1.0, 0.0),
        velocity_spread: 0.35,
        color_over_lifetime: ColorGradient::new(vec![
            ColorStop {
                time: 0.0,
                color: [0.88, 0.95, 1.0, 0.0],
            },
            ColorStop {
                time: 0.08,
                color: [0.88, 0.95, 1.0, 1.0],
            },
            ColorStop {
                time: 0.86,
                color: [0.88, 0.95, 1.0, 1.0],
            },
            ColorStop {
                time: 1.0,
                color: [0.88, 0.95, 1.0, 0.0],
            },
        ]),
        acceleration: Vector3::new(0.0, -0.16, 0.0),
        wind: Vector3::new(0.06, 0.0, 0.03),
        drag: 0.05,
        turbulence: 0.12,
        turbulence_frequency: 0.55,
        colliders: vec![ParticleCollider::Plane {
            point: Vector3::new(40.0, 0.0, 20.0),
            normal: Vector3::new(0.0, 1.0, 0.0),
            restitution: 0.0,
            friction: 0.9,
        }],
        billboard: ParticleBillboardMode::CameraFacing,
        seed: 0xA10_0004,
        ..Default::default()
    };

    let torch_fire = ParticleEffect {
        label: "Particle Gallery Torch Fire".into(),
        capacity: 512,
        material: ParticleMaterial {
            texture: flame_texture(),
            blend_mode: ParticleBlendMode::Additive,
            ..Default::default()
        },
        dimension: ParticleDimension::Scene3D,
        shape: EmitterShape::Sphere { radius: 0.12 },
        emission: ParticleEmission {
            rate: 80.0,
            ..Default::default()
        },
        lifetime: FloatRange::new(0.55, 1.0),
        speed: FloatRange::new(0.6, 1.4),
        size: FloatRange::new(0.28, 0.55),
        velocity_direction: Vector3::new(0.0, 1.0, 0.0),
        velocity_spread: 0.28,
        size_over_lifetime: Curve::linear(1.0, 0.3),
        color_over_lifetime: ColorGradient::new(vec![
            ColorStop {
                time: 0.0,
                color: [1.0, 0.86, 0.42, 1.0],
            },
            ColorStop {
                time: 0.45,
                color: [1.0, 0.38, 0.08, 0.85],
            },
            ColorStop {
                time: 1.0,
                color: [0.35, 0.05, 0.02, 0.0],
            },
        ]),
        acceleration: Vector3::new(0.0, 0.85, 0.0),
        drag: 0.4,
        turbulence: 0.35,
        turbulence_frequency: 3.0,
        billboard: ParticleBillboardMode::CameraFacing,
        seed: 0xA10_0005,
        ..Default::default()
    };

    [embers, mist, plasma, snow, torch_fire]
}

/// Spawns the particle gallery emitters and their accent lights.
fn spawn_particle_exhibit(ecs: &mut World) -> Vec<Entity> {
    let positions = [
        Point3::new(40.0, 0.75, 20.0),
        Point3::new(38.2, 1.2, 22.0),
        Point3::new(42.0, 2.2, 21.2),
        Point3::new(40.0, 8.7, 20.0),
        Point3::new(37.4, 1.62, 22.4),
    ];
    let mut entities = Vec::with_capacity(5);
    for (effect, position) in particle_exhibit_effects().into_iter().zip(positions) {
        entities.push(ecs.spawn_bundle((
            Position(position),
            Rotation::identity(),
            ParticleEmitter::new(Arc::new(effect)),
        )));
    }

    ecs.spawn_bundle((
        LightDescriptor::new_point(Vector3::new(1.0, 0.62, 0.28), 30.0),
        Position(Point3::new(40.0, 3.0, 20.0)),
        LightDirty(true),
    ));
    ecs.spawn_bundle((
        LightDescriptor::new_point(Vector3::new(0.28, 0.58, 1.0), 18.0),
        Position(Point3::new(42.0, 2.6, 21.2)),
        LightDirty(true),
    ));
    ecs.spawn_bundle((
        LightDescriptor::new_point(Vector3::new(1.0, 0.52, 0.18), 22.0),
        Position(Point3::new(37.4, 2.15, 22.4)),
        LightDirty(true),
    ));
    entities
}

// ── Static level colliders and player ────────────────────────────────

fn is_architecture_label(label: &str) -> bool {
    is_room_shell(label)
        || label.starts_with("Hall End ")
        || label.starts_with("Physics ")
        || label.starts_with("Particles ")
        || label.starts_with("Groups ")
}

/// Spawns colliders for the gallery floor and every authored/mirrored wall.
fn spawn_scene_colliders(ecs: &mut World, scene: &SceneBuilder) {
    for descriptor in &scene.entities {
        let label = descriptor.label.as_deref().unwrap_or("procgeo");
        let transform: Transform = descriptor.transform.clone().into();
        match &descriptor.shape {
            SceneShape::Plane { size, .. } if label == "Gallery Floor" => {
                let half_extents = Vector3::new(
                    size[0] * transform.scale.x.abs() * 0.5,
                    0.5,
                    size[1] * transform.scale.z.abs() * 0.5,
                );
                let center = Point3::new(
                    transform.position.x,
                    transform.position.y - 0.5,
                    transform.position.z,
                );
                spawn_static_collider_rotated(ecs, center, transform.rotation, half_extents, 0.9);
            }
            SceneShape::Box { size } if is_architecture_label(label) => {
                let half_extents = Vector3::new(
                    size[0] * transform.scale.x.abs() * 0.5,
                    size[1] * transform.scale.y.abs() * 0.5,
                    size[2] * transform.scale.z.abs() * 0.5,
                );
                let center = Point3::new(
                    transform.position.x,
                    transform.position.y,
                    transform.position.z,
                );
                spawn_static_collider_rotated(ecs, center, transform.rotation, half_extents, 0.8);
                if mirrors_into_second_row(label, transform.position.x) {
                    let mirrored = Point3::new(
                        transform.position.x,
                        transform.position.y,
                        2.0 * HALLWAY_MIRROR_Z - transform.position.z,
                    );
                    spawn_static_collider_rotated(
                        ecs,
                        mirrored,
                        transform.rotation,
                        half_extents,
                        0.8,
                    );
                }
            }
            _ => {}
        }
    }
}

const PLAYER_RADIUS: f32 = 0.35;
const PLAYER_HALF_HEIGHT: f32 = 0.55;
const PLAYER_CENTER_Y: f32 = PLAYER_HALF_HEIGHT + PLAYER_RADIUS;
const PLAYER_EYE_OFFSET: f32 = 0.68;
const THIRD_PERSON_DISTANCE: f32 = 5.0;
const THIRD_PERSON_TARGET_HEIGHT: f32 = 0.45;
const PLAYER_SPAWN_X: f32 = 0.0;
const PLAYER_SPAWN_Z: f32 = HALLWAY_MIRROR_Z;

fn player_controller_config() -> CharacterController3D {
    CharacterController3D::new()
        .with_jump_speed(5.0)
        .with_slopes(50.0, 40.0)
}

fn spawn_player(ecs: &mut World, scene: &SceneBuilder) -> Entity {
    let material = scene
        .materials
        .get("r3_cyan")
        .cloned()
        .unwrap_or_else(|| panic!("scene is missing the r3_cyan material"))
        .into_material_shader();
    let pose =
        PhysicsPose3D::from_position(Point3::new(PLAYER_SPAWN_X, PLAYER_CENTER_Y, PLAYER_SPAWN_Z));
    let player = spawn_physics_body(
        ecs,
        "Player",
        capsule(PLAYER_RADIUS, PLAYER_HALF_HEIGHT * 2.0, 24, 12),
        material,
        transform_from_pose(pose),
        RigidBody3D::kinematic(),
        Collider3D::new(ColliderShape3D::capsule(PLAYER_HALF_HEIGHT, PLAYER_RADIUS))
            .with_friction(0.0),
    );
    ecs.attach_bundle(
        &player,
        (player_controller_config(), CharacterState3D::default()),
    )
    .unwrap();
    player
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AioCameraMode {
    ThirdPerson,
    FirstPerson,
    Freecam,
}

impl AioCameraMode {
    fn next(self) -> Self {
        match self {
            Self::ThirdPerson => Self::FirstPerson,
            Self::FirstPerson => Self::Freecam,
            Self::Freecam => Self::ThirdPerson,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::ThirdPerson => "third person",
            Self::FirstPerson => "first person",
            Self::Freecam => "freecam",
        }
    }
}

fn third_person_camera_position(
    player_center: Point3<f32>,
    look: Rotation,
    max_distance: f32,
    obstruction: Option<f32>,
) -> Point3<f32> {
    let target = player_center + Vector3::new(0.0, THIRD_PERSON_TARGET_HEIGHT, 0.0);
    let (forward, _, _) = look.forward_right_up();
    let distance = match obstruction {
        Some(distance) => (distance - 0.2).clamp(0.5, max_distance),
        None => max_distance,
    };
    target - forward * distance
}

fn horizontal(vector: Vector3<f32>) -> Vector3<f32> {
    let flat = Vector3::new(vector.x, 0.0, vector.z);
    if flat.magnitude2() > 1.0e-6 {
        flat.normalize()
    } else {
        Vector3::new(0.0, 0.0, 0.0)
    }
}

/// Angular speed (rad/s) for right-stick look at full deflection.
const STICK_LOOK_SPEED: f32 = 2.0;

fn set_camera_pose(world: &World, camera: Entity, position: Point3<f32>, rotation: Rotation) {
    if let Some(positions) = world.get_component_store_mut::<Position>() {
        let store = positions.get_mut_store();
        if let Some(current) = store.get_component_mut(camera.index) {
            current.0 = position;
        } else {
            store.attach(camera.index, Position(position));
        }
    }
    if let Some(rotations) = world.get_component_store_mut::<Rotation>() {
        let store = rotations.get_mut_store();
        if let Some(current) = store.get_component_mut(camera.index) {
            *current = rotation;
        } else {
            store.attach(camera.index, rotation);
        }
    }
}

/// Keyboard movement vector shared by WASD and the arrow keys.
///
/// `x` is forward/backward and `y` is right/left, matching the engine's
/// movement-vector convention. Holding a WASD key and its arrow equivalent
/// together does not double the speed.
fn player_keyboard_movement(pressed: impl Fn(KeyCode) -> bool) -> Vector2<f64> {
    let forward = pressed(KeyCode::KeyW) || pressed(KeyCode::ArrowUp);
    let backward = pressed(KeyCode::KeyS) || pressed(KeyCode::ArrowDown);
    let left = pressed(KeyCode::KeyA) || pressed(KeyCode::ArrowLeft);
    let right = pressed(KeyCode::KeyD) || pressed(KeyCode::ArrowRight);
    Vector2::new(
        (forward as i32 - backward as i32) as f64,
        (right as i32 - left as i32) as f64,
    )
}

/// Drives the walkable player body and the third/first/free camera.
struct AioPlayerController {
    player: Entity,
    camera: Entity,
    mode: AioCameraMode,
    look: Rotation,
    switch_was_pressed: bool,
    jump_was_pressed: bool,
    access: ComponentAccess,
}

impl AioPlayerController {
    fn new(player: Entity, camera: Entity, mode: AioCameraMode, look: Rotation) -> Self {
        Self {
            player,
            camera,
            mode,
            look,
            switch_was_pressed: false,
            jump_was_pressed: false,
            access: ComponentAccess::new()
                .reads::<InputSnapshot>()
                .reads::<InputCapture>()
                .reads::<CursorGrabState>()
                .reads::<ActiveCamera>()
                .reads::<PhysicsWorld3D>()
                .writes::<Position>()
                .writes::<Rotation>()
                .writes::<CharacterController3D>()
                .writes::<JumpRequest3D>(),
        }
    }

    fn set_player_velocity(&self, commands: &mut Commands, velocity: Vector3<f32>) {
        let mut controller = player_controller_config();
        controller.desired_velocity = velocity;
        commands.attach_component(&self.player, controller);
    }
}

impl System for AioPlayerController {
    fn name(&self) -> &str {
        "aio_player_controller"
    }

    fn access(&self) -> &ComponentAccess {
        &self.access
    }

    fn run(&mut self, world: &World, commands: &mut Commands) {
        let Some(input) = world.get_resource::<InputSnapshot>() else {
            return;
        };
        let dt = world
            .get_resource::<DeltaTime>()
            .map_or(0.0, |delta| delta.0 as f32);
        let camera_active = world
            .get_resource::<ActiveCamera>()
            .is_some_and(|active| active.0 == self.camera);
        if !camera_active {
            self.set_player_velocity(commands, Vector3::new(0.0, 0.0, 0.0));
            return;
        }

        let pressed = |key: KeyCode| {
            input
                .0
                .button_state_any(&InputButton::Keyboard(PhysicalKey::Code(key)))
                .map(|(_, pressed)| pressed)
                .unwrap_or(false)
        };
        let gamepad_pressed = |button: GamepadButton| {
            input
                .0
                .button_state_any(&InputButton::Gamepad(button))
                .map(|(_, pressed)| pressed)
                .unwrap_or(false)
        };

        let switch_pressed = pressed(KeyCode::KeyC);
        if switch_pressed && !self.switch_was_pressed {
            self.mode = self.mode.next();
            info!("Camera mode: {}", self.mode.label());
            if self.mode != AioCameraMode::Freecam
                && let Some(rotation) = world
                    .get_component_store::<Rotation>()
                    .and_then(|store| store.get_component(self.camera.index).copied())
            {
                self.look = rotation;
            }
        }
        self.switch_was_pressed = switch_pressed;

        // Jump is Space on keyboard and B (East) on a gamepad.
        let jump = pressed(KeyCode::Space) || gamepad_pressed(GamepadButton::East);

        if self.mode == AioCameraMode::Freecam {
            self.set_player_velocity(commands, Vector3::new(0.0, 0.0, 0.0));
            self.jump_was_pressed = jump;
            return;
        }

        let cursor_grabbed = world
            .get_resource::<CursorGrabState>()
            .is_some_and(|grab| grab.0);
        let ui_drag = world
            .get_resource::<InputCapture>()
            .is_some_and(|capture| capture.mouse_drag);

        let touch_cfg = touch_controls();
        let gesture = input.0.has_active_touches().then(|| {
            input
                .0
                .touch_gesture_with_config(touch_cfg.joystick_radius, touch_cfg.joystick_deadzone)
        });

        let mouse_look = if cursor_grabbed && !ui_drag {
            input
                .0
                .delta_state_any(&InputAxis::MouseMovement)
                .map(|(_, delta)| Vector2::new(delta.x as f32, delta.y as f32))
                .unwrap_or(Vector2::new(0.0, 0.0))
        } else {
            Vector2::new(0.0, 0.0)
        };
        let stick_look = input
            .0
            .delta_state_any(&InputAxis::GamepadRightStick)
            .map(|(_, delta)| Vector2::new(delta.x as f32, delta.y as f32))
            .unwrap_or(Vector2::new(0.0, 0.0));
        let touch_look = gesture
            .as_ref()
            .map(|gesture| gesture.look_delta)
            .unwrap_or(Vector2::new(0.0, 0.0));

        let pitch_delta = mouse_look.x * 1.5 + stick_look.x * STICK_LOOK_SPEED * dt
            - touch_look.y as f32 * touch_cfg.look_sensitivity;
        let yaw_delta = -mouse_look.y * 1.5
            - stick_look.y * STICK_LOOK_SPEED * dt
            - touch_look.x as f32 * touch_cfg.look_sensitivity;
        if pitch_delta != 0.0 {
            self.look.rotate_pitch_clamped(Rad(pitch_delta), Rad(1.45));
        }
        if yaw_delta != 0.0 {
            self.look.rotate_yaw(Rad(yaw_delta));
        }

        // Internal movement convention: x = forward, y = right. Touch uses
        // its own joystick when a movement finger is down; the left stick
        // takes priority over keyboard, which supports WASD and arrow keys.
        let move_vec = if let Some(gesture) = gesture
            .as_ref()
            .filter(|gesture| gesture.joystick_origin.is_some())
        {
            Vector2::new(gesture.move_vector.y, gesture.move_vector.x)
        } else {
            let (gamepad_active, gamepad_move) = input.0.movement_vector(
                Some(&InputAxis::GamepadLeftStick),
                &InputButton::Keyboard(PhysicalKey::Code(KeyCode::KeyW)),
                &InputButton::Keyboard(PhysicalKey::Code(KeyCode::KeyS)),
                &InputButton::Keyboard(PhysicalKey::Code(KeyCode::KeyA)),
                &InputButton::Keyboard(PhysicalKey::Code(KeyCode::KeyD)),
            );
            if gamepad_active {
                gamepad_move
            } else {
                player_keyboard_movement(pressed)
            }
        };
        let sprint = pressed(KeyCode::ShiftLeft) || pressed(KeyCode::ShiftRight);
        let speed = if sprint { 7.5 } else { 4.0 };
        let (forward, right, _) = self.look.forward_right_up();
        let velocity = horizontal(forward) * (move_vec.x as f32 * speed)
            + horizontal(right) * (move_vec.y as f32 * speed);
        self.set_player_velocity(commands, velocity);

        if jump && !self.jump_was_pressed {
            commands.attach_component(&self.player, JumpRequest3D);
        }
        self.jump_was_pressed = jump;

        let player_position = world
            .get_component_store::<Position>()
            .and_then(|store| store.get_component(self.player.index).copied())
            .map_or(
                Point3::new(PLAYER_SPAWN_X, PLAYER_CENTER_Y, PLAYER_SPAWN_Z),
                |position| position.0,
            );
        let camera_position = match self.mode {
            AioCameraMode::FirstPerson => {
                player_position + Vector3::new(0.0, PLAYER_EYE_OFFSET, 0.0)
            }
            AioCameraMode::ThirdPerson => {
                let (forward, _, _) = self.look.forward_right_up();
                let target = player_position + Vector3::new(0.0, THIRD_PERSON_TARGET_HEIGHT, 0.0);
                let obstruction = world.get_resource::<PhysicsWorld3D>().and_then(|physics| {
                    let filter = match physics.handle_for(self.player) {
                        Some(handle) => QueryFilter::new().excluding(handle).with_sensors(false),
                        None => QueryFilter::new().with_sensors(false),
                    };
                    physics
                        .cast_ray(target, -forward, THIRD_PERSON_DISTANCE, &filter)
                        .map(|hit| hit.distance)
                });
                third_person_camera_position(
                    player_position,
                    self.look,
                    THIRD_PERSON_DISTANCE,
                    obstruction,
                )
            }
            AioCameraMode::Freecam => unreachable!(),
        };
        set_camera_pose(world, self.camera, camera_position, self.look);
    }
}

fn spawn_scene_model(
    ecs: &mut World,
    label: &str,
    mesh: ignit::resources::MeshDescriptor,
    material: Arc<ignit::resources::MaterialShaderDescriptor>,
    transform: Transform,
) -> Entity {
    let mut instances = ModelInstances::new();
    instances.add_instance(transform);
    ecs.spawn_bundle((
        ModelDescriptor {
            label: label.to_string(),
            mesh: Arc::new(mesh),
            materials: vec![material],
        },
        instances,
        ModelDirty(true),
    ))
}

/// Spawns the scene's groups and entities, mirroring authored parent links
/// into the ECS transform hierarchy.
///
/// Grouped entities use a local [`LocalTransform`] node so parent motion
/// propagates; ungrouped entities keep the direct instance placement path.
/// Returns the spawned entity handles keyed by document ID.
fn spawn_scene_document(ecs: &mut World, scene: &SceneBuilder) -> HashMap<String, Entity> {
    let mut nodes = HashMap::new();

    for group in &scene.groups {
        let Some(id) = group.id.as_deref() else {
            continue;
        };
        let transform = Transform::from(group.transform.clone());
        let entity = ecs.spawn_bundle((LocalTransform(transform), Slots::new()));
        nodes.insert(id.to_string(), entity);
    }

    let built = scene.build();
    for (descriptor, (mesh, material, transform)) in scene.entities.iter().zip(built) {
        let label = descriptor.label.as_deref().unwrap_or("procgeo");
        let parented = descriptor
            .id
            .as_deref()
            .is_some_and(|id| scene.parent_of(id).is_some());
        let entity = if parented {
            spawn_hierarchy_model(ecs, label, mesh.clone(), material.clone(), Some(transform))
        } else {
            spawn_scene_model(ecs, label, mesh.clone(), material.clone(), transform)
        };
        if let Some(id) = &descriptor.id {
            nodes.insert(id.clone(), entity);
        }

        if !parented && mirrors_into_second_row(label, transform.position.x) {
            let mut mirrored = transform;
            mirrored.position.z = 2.0 * HALLWAY_MIRROR_Z - mirrored.position.z;
            let room = second_row_room_name(transform.position.x);
            let kind = room_shell_kind(label);
            spawn_scene_model(ecs, &format!("{room} {kind}"), mesh, material, mirrored);
        }
    }

    for relationship in &scene.parents {
        let (Some(parent), Some(child)) = (
            nodes.get(&relationship.parent).copied(),
            nodes.get(&relationship.child).copied(),
        ) else {
            continue;
        };
        let _ = ignit::ecs::hierarchy::add_child(ecs, &parent, &child);
    }

    nodes
}

// ── Groups & Slots room (second-row room beyond Physics) ───────────

/// Entities driven by [`GroupsShowcaseDriver`] in the Groups & Slots room.
struct GroupsShowcase {
    orbit: Entity,
    carrier: Entity,
    _followers: [Entity; 2],
    _orbit_children: [Entity; 2],
}

fn hierarchy_transform(position: Vector3<f32>, rotation: Quaternion<f32>) -> Transform {
    Transform::new(position, rotation, Vector3::new(1.0, 1.0, 1.0))
}

fn identity_rotation() -> Quaternion<f32> {
    Quaternion::new(1.0, 0.0, 0.0, 0.0)
}

/// Spawns one model whose placement lives in a [`LocalTransform`] node. An
/// identity instance keeps the model composable with parent and attachment
/// transforms during realization.
fn spawn_hierarchy_model(
    ecs: &mut World,
    label: &str,
    mesh: ignit::resources::MeshDescriptor,
    material: Arc<ignit::resources::MaterialShaderDescriptor>,
    local: Option<Transform>,
) -> Entity {
    let mut instances = ModelInstances::new();
    instances.add_instance(Transform::identity());
    let entity = ecs.spawn_bundle((
        ModelDescriptor {
            label: label.to_string(),
            mesh: Arc::new(mesh),
            materials: vec![material],
        },
        instances,
        ModelDirty(true),
    ));
    if let Some(local) = local {
        ecs.attach_component(&entity, LocalTransform(local))
            .expect("fresh hierarchy entity is valid");
    }
    entity
}

/// Configures the authored Groups & Slots scene nodes for runtime animation.
///
/// The left cluster keeps its scene parent links so the orbit group rotates
/// its children through `Parent`. The right cluster is a moving carrier whose
/// two held objects are converted from scene children into named-slot
/// attachments so their transforms follow without per-frame updates.
fn configure_groups_showcase(ecs: &mut World, nodes: &HashMap<String, Entity>) -> GroupsShowcase {
    let node = |id: &str| {
        nodes
            .get(id)
            .copied()
            .unwrap_or_else(|| panic!("scene is missing groups showcase node '{id}'"))
    };
    let orbit = node("groups_orbit");
    let golden = node("groups_orbit_gold");
    let pink = node("groups_orbit_pink");
    let carrier = node("groups_carrier");
    let follower_left = node("groups_held_red");
    let follower_right = node("groups_held_green");

    let mut slots = Slots::new();
    slots.insert(
        "left",
        Slot::host(hierarchy_transform(
            Vector3::new(-0.85, 0.0, 0.0),
            identity_rotation(),
        )),
    );
    slots.insert(
        "right",
        Slot::host(hierarchy_transform(
            Vector3::new(0.85, 0.25, 0.0),
            identity_rotation(),
        )),
    );
    ecs.attach_component(&carrier, slots)
        .expect("carrier is valid");

    for (follower, slot) in [(&follower_left, "left"), (&follower_right, "right")] {
        ignit::ecs::hierarchy::detach_from_parent(ecs, follower);
        attach_to_slot(
            ecs,
            follower,
            &carrier,
            slot,
            Transform::identity(),
            TransformInheritance::FULL,
        )
        .expect("slot attachment");
    }

    GroupsShowcase {
        orbit,
        carrier,
        _followers: [follower_left, follower_right],
        _orbit_children: [golden, pink],
    }
}

/// Animates the Groups & Slots exhibit: the orbit group rotates its children
/// through `Parent`, while the carrier sweeps its slots and the two attached
/// followers follow without their own transform updates.
struct GroupsShowcaseDriver {
    showcase: GroupsShowcase,
    elapsed: f32,
    access: ComponentAccess,
}

impl GroupsShowcaseDriver {
    fn new(showcase: GroupsShowcase) -> Self {
        Self {
            showcase,
            elapsed: 0.0,
            access: ComponentAccess::new().writes::<LocalTransform>(),
        }
    }
}

impl System for GroupsShowcaseDriver {
    fn name(&self) -> &str {
        "groups_showcase_driver"
    }

    fn access(&self) -> &ComponentAccess {
        &self.access
    }

    fn run(&mut self, world: &World, commands: &mut Commands) {
        let dt = world
            .get_resource::<DeltaTime>()
            .map_or(0.016, |delta| delta.0 as f32);
        self.elapsed += dt;
        let t = self.elapsed;

        let orbit = hierarchy_transform(
            Vector3::new(47.8, 2.6 + (t * 1.3).sin() * 0.2, 20.5),
            Quaternion::from_axis_angle(Vector3::unit_y(), Rad(t * 0.8)),
        );
        commands.attach_component(&self.showcase.orbit, LocalTransform(orbit));

        let angle = t * 0.65;
        let center = Vector3::new(51.5, 2.2, 20.5);
        let position = Vector3::new(
            center.x + angle.sin() * 0.9,
            center.y + (angle * 1.4).sin() * 0.35,
            center.z + angle.cos() * 0.9,
        );
        let rotation = Quaternion::from_axis_angle(Vector3::unit_y(), Rad(-angle));
        commands.attach_component(
            &self.showcase.carrier,
            LocalTransform(hierarchy_transform(position, rotation)),
        );
    }
}

// ── Physics gallery (new second-row room) ──────────────────────────

const PHYSICS_ROOM_X: f32 = 30.0;
const PHYSICS_ROOM_Z: f32 = 20.0;
const PHYSICS_RESET_SECONDS: f32 = 7.0;
const PHYSICS_TRIGGER_X: f32 = 32.0;
const PHYSICS_TRIGGER_Y: f32 = 1.2;
const PHYSICS_TRIGGER_Z: f32 = 17.0;

/// Bodies the driver returns to their starting poses, plus the platform it
/// sweeps back and forth.
struct PhysicsGallery {
    reset_bodies: Vec<(Entity, PhysicsPose3D)>,
    platform: Entity,
    player: Entity,
    trigger: Entity,
}

/// Spawns the physics exhibit: a static floor, a leaning crate tower, three
/// bouncy balls, and a sweeping kinematic platform with a rider.
fn spawn_physics_gallery(ecs: &mut World, scene: &SceneBuilder, player: Entity) -> PhysicsGallery {
    let material = |name: &str| {
        scene
            .materials
            .get(name)
            .cloned()
            .unwrap_or_else(|| panic!("scene is missing the {name} material"))
            .into_material_shader()
    };

    // The floor, side walls and back wall come from the gallery colliders.
    // An invisible curb across the open entrance keeps bouncing props inside
    // the room instead of letting them roll into the hallway.
    spawn_static_collider(
        ecs,
        Point3::new(PHYSICS_ROOM_X, 0.6, PHYSICS_ROOM_Z - 5.0),
        Vector3::new(5.0, 0.6, 0.05),
        0.6,
    );

    let mut reset_bodies = Vec::new();

    // A leaning tower: every crate sits a little further along +X than the one
    // below it, so the centre of mass eventually leaves the base and it falls.
    let crate_material = material("r3_orange");
    for level in 0..6 {
        let x = 28.0 + level as f32 * 0.16;
        let y = 0.35 + level as f32 * 0.72;
        let pose = PhysicsPose3D::from_position(Point3::new(x, y, 20.8));
        let entity = spawn_physics_body(
            ecs,
            &format!("Physics Crate {level}"),
            box_(Vector3::new(0.7, 0.7, 0.7)),
            crate_material.clone(),
            transform_from_pose(pose),
            RigidBody3D::dynamic().with_damping(0.05, 0.2),
            Collider3D::new(ColliderShape3D::cuboid(Vector3::new(0.35, 0.35, 0.35)))
                .with_friction(0.85),
        );
        reset_bodies.push((entity, pose));
    }

    // Balls with high restitution, dropped from different heights so the
    // bounces stay out of phase.
    let ball_material = material("r3_cyan");
    for (index, (x, z, y)) in [(31.8, 18.9, 3.6), (30.4, 21.9, 4.4), (32.3, 21.2, 5.2)]
        .into_iter()
        .enumerate()
    {
        let pose = PhysicsPose3D::from_position(Point3::new(x, y, z));
        let entity = spawn_physics_body(
            ecs,
            &format!("Physics Ball {index}"),
            uv_sphere(0.35, 24, 12),
            ball_material.clone(),
            transform_from_pose(pose),
            RigidBody3D::dynamic().with_damping(0.05, 0.15),
            Collider3D::new(ColliderShape3D::ball(0.35))
                .with_friction(0.4)
                .with_restitution(0.72),
        );
        reset_bodies.push((entity, pose));
    }

    // A kinematic platform the driver sweeps sideways, carrying a crate.
    let platform_pose = PhysicsPose3D::new(
        Point3::new(PHYSICS_ROOM_X, 1.0, 23.0),
        Quaternion::new(1.0, 0.0, 0.0, 0.0),
    );
    let platform = spawn_physics_body(
        ecs,
        "Physics Platform",
        box_(Vector3::new(3.2, 0.2, 1.4)),
        material("gunmetal"),
        transform_from_pose(platform_pose),
        RigidBody3D::kinematic(),
        Collider3D::new(ColliderShape3D::cuboid(Vector3::new(1.6, 0.1, 0.7))).with_friction(0.9),
    );

    let rider_pose = PhysicsPose3D::from_position(Point3::new(PHYSICS_ROOM_X, 1.45, 23.0));
    let rider = spawn_physics_body(
        ecs,
        "Physics Rider",
        box_(Vector3::new(0.6, 0.6, 0.6)),
        material("r3_purple"),
        transform_from_pose(rider_pose),
        RigidBody3D::dynamic(),
        Collider3D::new(ColliderShape3D::cuboid(Vector3::new(0.3, 0.3, 0.3))).with_friction(0.95),
    );
    reset_bodies.push((rider, rider_pose));

    // A translucent sensor near the room entrance. Walking the main player
    // through it changes the driver's inside flag, logs the transition, and
    // plays the same one-shot chime as the audio room.
    let trigger_pose = PhysicsPose3D::from_position(Point3::new(
        PHYSICS_TRIGGER_X,
        PHYSICS_TRIGGER_Y,
        PHYSICS_TRIGGER_Z,
    ));
    let trigger = spawn_physics_body(
        ecs,
        "Physics Trigger",
        box_(Vector3::new(1.6, 2.2, 1.6)),
        material("pane_green"),
        transform_from_pose(trigger_pose),
        RigidBody3D::fixed(),
        Collider3D::new(ColliderShape3D::cuboid(Vector3::new(0.8, 1.1, 0.8))).as_sensor(),
    );

    PhysicsGallery {
        reset_bodies,
        platform,
        player,
        trigger,
    }
}

fn transform_from_pose(pose: PhysicsPose3D) -> Transform {
    Transform::new(
        Vector3::new(pose.position.x, pose.position.y, pose.position.z),
        pose.rotation,
        Vector3::new(1.0, 1.0, 1.0),
    )
}

/// Spawns a static collider without a rendered mesh.
fn spawn_static_collider(
    ecs: &mut World,
    center: Point3<f32>,
    half_extents: Vector3<f32>,
    friction: f32,
) {
    spawn_static_collider_rotated(
        ecs,
        center,
        Quaternion::new(1.0, 0.0, 0.0, 0.0),
        half_extents,
        friction,
    );
}

fn spawn_static_collider_rotated(
    ecs: &mut World,
    center: Point3<f32>,
    rotation: Quaternion<f32>,
    half_extents: Vector3<f32>,
    friction: f32,
) {
    ecs.spawn_bundle((
        RigidBody3D::fixed(),
        Collider3D::new(ColliderShape3D::cuboid(half_extents)).with_friction(friction),
        Position(center),
        Rotation(rotation),
    ));
}

/// Spawns one rendered model that is also a physics body.
fn spawn_physics_body(
    ecs: &mut World,
    label: &str,
    mesh: ignit::resources::MeshDescriptor,
    material: Arc<ignit::resources::MaterialShaderDescriptor>,
    transform: Transform,
    body: RigidBody3D,
    collider: Collider3D,
) -> Entity {
    let mut instances = ModelInstances::new();
    instances.add_instance(transform);
    ecs.spawn_bundle((
        ModelDescriptor {
            label: label.to_string(),
            mesh: Arc::new(mesh),
            materials: vec![material],
        },
        instances,
        ModelDirty(true),
        Position(Point3::new(
            transform.position.x,
            transform.position.y,
            transform.position.z,
        )),
        Rotation(transform.rotation),
        body,
        collider,
    ))
}

/// Drives the physics gallery: sweeps the platform, resets the props every few
/// seconds, and copies simulated poses into the rendered model instances.
struct PhysicsGalleryDriver {
    gallery: PhysicsGallery,
    elapsed: f32,
    sweep_phase: f32,
    next_reset: f32,
    inside_trigger: bool,
    access: ComponentAccess,
}

impl PhysicsGalleryDriver {
    fn new(gallery: PhysicsGallery) -> Self {
        Self {
            gallery,
            elapsed: 0.0,
            sweep_phase: 0.0,
            next_reset: PHYSICS_RESET_SECONDS,
            inside_trigger: false,
            access: ComponentAccess::new()
                .reads::<Events<CollisionEvent3D>>()
                .writes::<Events<AudioEvent>>()
                .writes::<KinematicTarget3D>()
                .writes::<TeleportRequest3D>(),
        }
    }
}

impl System for PhysicsGalleryDriver {
    fn name(&self) -> &str {
        "physics_gallery_driver"
    }

    fn access(&self) -> &ComponentAccess {
        &self.access
    }

    fn run(&mut self, world: &World, commands: &mut Commands) {
        let dt = world
            .get_resource::<DeltaTime>()
            .map_or(0.0, |delta| delta.0 as f32);
        self.elapsed += dt;

        let x = PHYSICS_ROOM_X + (self.sweep_phase * 0.7).sin() * 1.4;
        commands.attach_component(
            &self.gallery.platform,
            KinematicTarget3D::new(platform_pose(x)),
        );

        if self.elapsed >= self.next_reset {
            for (entity, pose) in &self.gallery.reset_bodies {
                commands.attach_component(entity, TeleportRequest3D::new(*pose));
            }
            // Restart the sweep from the centre too, so the rider's reset pose
            // is directly above the platform it is meant to land on.
            self.sweep_phase = 0.0;
            commands.attach_component(
                &self.gallery.platform,
                KinematicTarget3D::new(platform_pose(PHYSICS_ROOM_X)),
            );
            self.next_reset += PHYSICS_RESET_SECONDS;
        }

        self.sweep_phase += dt;

        if let Some(events) = world.get_resource::<Events<CollisionEvent3D>>() {
            for event in events.read() {
                if !event.sensor
                    || !event.involves(self.gallery.trigger)
                    || event.other(self.gallery.trigger) != Some(self.gallery.player)
                {
                    continue;
                }
                match event.phase {
                    CollisionPhase::Started if !self.inside_trigger => {
                        self.inside_trigger = true;
                        info!("Player entered the physics sensor");
                        play_physics_sensor_chime(world);
                    }
                    CollisionPhase::Stopped if self.inside_trigger => {
                        self.inside_trigger = false;
                        info!("Player left the physics sensor");
                    }
                    _ => {}
                }
            }
        }
    }
}

fn play_physics_sensor_chime(world: &World) {
    if let Some(mut events) = world.get_resource_mut::<Events<AudioEvent>>() {
        events.send(AudioEvent::Play(
            AudioPlayRequest::new("Audio/room_enter.wav")
                .on_bus(AudioBusId::Sfx)
                .at(Point3::new(
                    PHYSICS_TRIGGER_X,
                    PHYSICS_TRIGGER_Y,
                    PHYSICS_TRIGGER_Z,
                ))
                .with_settings(PlaybackSettings::new().with_volume(0.85)),
        ));
    }
}

fn platform_pose(x: f32) -> PhysicsPose3D {
    PhysicsPose3D::new(
        Point3::new(x, 1.0, 23.0),
        Quaternion::new(1.0, 0.0, 0.0, 0.0),
    )
}

/// Ensures the example's runtime assets resolve when launched from the
/// workspace root with `cargo run -p template_all_in_one`.
fn ensure_asset_working_directory() {
    if std::path::Path::new("Assets").is_dir() {
        return;
    }
    let manifest_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    if manifest_dir.join("Assets").is_dir() {
        let _ = std::env::set_current_dir(manifest_dir);
    }
}

/// Path of the loadable 2D physics showcase scene.
const AIO_2D_SCENE_PATH: &str = "Scenes/physics_2d.ron";

/// Loads the all-in-one 2D physics scene from the asset root.
fn load_aio_2d_scene() -> Result<Scene2D, String> {
    let resolved =
        ignit::scene_document::resolve_scene_document_from_file_manager(AIO_2D_SCENE_PATH)
            .map_err(|error| error.to_string())?;
    resolved
        .document
        .as_scene_2d()
        .cloned()
        .ok_or_else(|| format!("{AIO_2D_SCENE_PATH} is not a 2D scene document"))
}

/// Loads the nested 2D layer from the root 3D scene, when present.
fn load_aio_nested_2d_scene() -> Option<Scene2D> {
    let resolved =
        ignit::scene_document::resolve_scene_document_from_file_manager("Scenes/procgeo_demo.ron")
            .ok()?;
    ignit::scene_document::compose_resolved_scene(&resolved).scene_2d
}

/// Returns the active editor document when it is a 2D scene.
fn active_editor_scene_2d(world: &World) -> Option<Scene2D> {
    let shell = world.get_resource::<ignit::editor::EditorShell>()?;
    let document = shell.active_document()?;
    let scene = document
        .as_any()
        .downcast_ref::<ignit::scene_document::Scene2DEditorDocument>()?;
    Some(scene.scene().clone())
}

/// Toggles the playable 2D physics scene with Tab while the editor is hidden.
struct Aio2DSceneModule;

impl Module for Aio2DSceneModule {
    fn setup(
        &self,
        _ecs: &mut World,
        _device: &ignit::wgpu::Device,
        _queue: &ignit::wgpu::Queue,
    ) -> Vec<Box<dyn System>> {
        Vec::new()
    }

    fn ui_systems(&self, _ecs: &mut World) -> Vec<Box<dyn UiSystem>> {
        vec![Box::new(Aio2DSceneSystem::default())]
    }
}

#[derive(Default)]
struct Aio2DSceneSystem {
    active: bool,
    nested_active: bool,
    nested_loaded: bool,
    nested_scene: Option<Scene2D>,
    restore_nested: bool,
    toggle_was_pressed: bool,
    was_editor_visible: bool,
    entities: Vec<Entity>,
    camera: Option<Entity>,
    saved_grab: Option<bool>,
}

impl Aio2DSceneSystem {
    fn activate(&mut self, world: &mut World) {
        let scene = match load_aio_2d_scene() {
            Ok(scene) => scene,
            Err(error) => {
                error!("Failed to load 2D physics scene: {error}");
                return;
            }
        };
        self.spawn_scene(world, &scene);
        info!("2D physics scene active — press Tab to return to the 3D gallery");
    }

    fn spawn_scene(&mut self, world: &mut World, scene: &Scene2D) {
        self.spawn_entities(world, scene, None, true);
        self.active = true;
        self.nested_active = false;
        self.restore_nested = false;
    }

    fn spawn_nested_scene(&mut self, world: &mut World, scene: &Scene2D) {
        self.spawn_entities(world, scene, Some(Scene2DViewport::default()), false);
        self.active = false;
        self.nested_active = true;
        update_nested_2d_viewport(world);
    }

    fn spawn_entities(
        &mut self,
        world: &mut World,
        scene: &Scene2D,
        viewport: Option<Scene2DViewport>,
        capture_cursor: bool,
    ) {
        let mut physics = PhysicsWorld2D::new();
        if let Some(settings) = &scene.physics {
            physics.set_gravity(Vector2::new(settings.gravity[0], settings.gravity[1]));
            physics.set_pixels_per_meter(settings.pixels_per_meter);
            *physics.clock_mut() = FixedStep::new(settings.rate_hz);
        } else {
            *physics.clock_mut() = FixedStep::new(DEFAULT_SCENE_2D_RATE_HZ);
            physics.set_pixels_per_meter(DEFAULT_SCENE_2D_PIXELS_PER_METER);
        }
        world.insert_resource(physics);

        for shape in &scene.shapes {
            let entity = world.spawn_entity();
            let _ = world.attach_component(&entity, Shape2D::from_scene_2d(shape));
            let transform: Transform2D = scene.shape_world_transform(shape).into();
            let _ = world.attach_component(&entity, transform);
            if let Some(decl) = &shape.physics {
                let _ = world.attach_component(&entity, RigidBody2D::from_scene_2d(decl));
                let _ = world.attach_component(&entity, Collider2D::from_scene_2d(decl, shape));
            }
            self.entities.push(entity);
        }

        let camera_entity = world.spawn_entity();
        let camera = scene
            .camera
            .as_ref()
            .map(Camera2DComponent::from_scene_2d)
            .unwrap_or_else(|| Camera2DComponent(Camera2D::default()));
        let _ = world.attach_component(&camera_entity, camera);
        world.insert_resource(ActiveCamera2D(camera_entity));
        self.camera = Some(camera_entity);

        if let Some(mut batch) = world.get_resource_mut::<Scene2DBatch>() {
            batch.clear();
            batch.set_background(scene.background);
        }
        world.insert_resource(viewport.unwrap_or_default());
        if capture_cursor {
            if self.saved_grab.is_none() {
                self.saved_grab = world.get_resource::<CursorGrabState>().map(|state| state.0);
            }
            set_cursor_grabbed_aio(world, false);
        }
    }

    fn try_spawn_nested(&mut self, world: &mut World) {
        if !self.nested_loaded {
            self.nested_loaded = true;
            self.nested_scene = load_aio_nested_2d_scene();
        }
        let Some(scene) = self.nested_scene.clone() else {
            return;
        };
        self.spawn_nested_scene(world, &scene);
    }

    fn deactivate(&mut self, world: &mut World, restore_cursor: bool, clear_batch: bool) {
        if let Some(camera) = self.camera.take() {
            world.despawn_entity(&camera);
        }
        for entity in self.entities.drain(..) {
            world.despawn_entity(&entity);
        }
        world.insert_resource(PhysicsWorld2D::new());
        world.insert_resource(Scene2DViewport::default());
        if clear_batch && let Some(mut batch) = world.get_resource_mut::<Scene2DBatch>() {
            batch.clear();
            batch.set_background(None);
        }
        if let Some(grabbed) = self.saved_grab.take()
            && restore_cursor
        {
            set_cursor_grabbed_aio(world, grabbed);
        }
        self.active = false;
        self.nested_active = false;
        self.restore_nested = false;
    }
}

fn update_nested_2d_viewport(world: &mut World) {
    let base_aspect = world
        .get_resource::<ignit::ecs_bridge::SceneViewport>()
        .filter(|viewport| viewport.valid && viewport.width > 0.0 && viewport.height > 0.0)
        .map(|viewport| viewport.width / viewport.height)
        .or_else(|| {
            world
                .get_resource::<ignit::ecs_bridge::WindowSize>()
                .filter(|window| window.0.x > 0 && window.0.y > 0)
                .map(|window| window.0.x as f32 / window.0.y as f32)
        })
        .unwrap_or(16.0 / 9.0);
    world.insert_resource(Scene2DViewport::bottom_right(
        base_aspect,
        16.0 / 9.0,
        0.32,
        0.02,
    ));
}

fn set_cursor_grabbed_aio(world: &mut World, grabbed: bool) {
    if let Some(mut events) = world.get_resource_mut::<EngineEvents>() {
        events.0.push(EngineEvent::CursorGrabbed(grabbed));
        events.0.push(EngineEvent::CursorVisible(!grabbed));
    }
    if let Some(mut state) = world.get_resource_mut::<CursorGrabState>() {
        state.0 = grabbed;
    }
}

impl UiSystem for Aio2DSceneSystem {
    fn name(&self) -> &str {
        "aio_2d_scene_mode"
    }

    fn run(&mut self, world: &mut World) {
        let input = world
            .get_resource::<UiFrameInput>()
            .map(|input| input.0.clone())
            .or_else(|| {
                world
                    .get_resource::<UiInputState>()
                    .map(|input| (*input).clone())
            })
            .unwrap_or_default();
        let held = input.key_down(UiKey::Tab);
        let toggle = input.key_pressed(UiKey::Tab) && !self.toggle_was_pressed;
        self.toggle_was_pressed = held;

        let editor_visible = world
            .get_resource::<ignit::editor_app::EditorAppState>()
            .is_some_and(|state| state.visible);
        if editor_visible {
            if self.active || self.nested_active {
                let editor_is_2d = active_editor_scene_2d(world).is_some();
                self.deactivate(world, false, !editor_is_2d);
            }
            self.was_editor_visible = true;
            return;
        }
        if self.was_editor_visible {
            self.was_editor_visible = false;
            if let Some(scene) = active_editor_scene_2d(world) {
                self.spawn_scene(world, &scene);
                info!("2D editor scene active in-game — press Tab to return to the 3D gallery");
                return;
            }
            self.try_spawn_nested(world);
            return;
        }
        if !self.active && !self.nested_active {
            self.try_spawn_nested(world);
        }
        if self.nested_active {
            update_nested_2d_viewport(world);
        }
        let modal = world
            .get_resource::<InputCapture>()
            .is_some_and(|capture| capture.modal);
        if modal || !toggle {
            return;
        }
        if self.active {
            let restore_nested = self.restore_nested;
            self.restore_nested = false;
            self.deactivate(world, true, true);
            info!("Returned to the 3D gallery — press Tab to expand the 2D scene");
            if restore_nested {
                self.try_spawn_nested(world);
                if self.nested_active {
                    update_nested_2d_viewport(world);
                }
            }
        } else {
            let restore_nested = self.nested_active;
            if restore_nested {
                self.deactivate(world, false, true);
            }
            self.activate(world);
            self.restore_nested = restore_nested && self.active;
        }
    }
}

/// Starts the all-in-one gallery on the current platform.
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

    // The new-UI debug overlay renders through the same text engine as the
    // UI layer, so it is created before the modules are registered.
    let ui_text = Arc::new(Mutex::new(ignit::ui_text::TextEngine::new()));

    let present_mode = match std::env::var("IGNIT_PRESENT_MODE").as_deref() {
        Ok("immediate") => Some(ignit::wgpu::PresentMode::Immediate),
        Ok("mailbox") => Some(ignit::wgpu::PresentMode::Mailbox),
        Ok("fifo") => Some(ignit::wgpu::PresentMode::Fifo),
        Ok("fiforelaxed") => Some(ignit::wgpu::PresentMode::FifoRelaxed),
        _ => None,
    };

    // `IGNIT_PRESENT_MODE` overrides the default VSync mode for benchmarks.
    let app_settings = AppSettings {
        fullscreen: std::env::var("IGNIT_FULLSCREEN").map_or(true, |value| value != "0"),
        present_mode,
        name: NAME.to_string(),
        // Showcase the higher-quality LUT-based SMAA path in the flagship example.
        anti_aliasing: AntiAliasing::Smaa,
        // The polished marble hallway and R1/R6 gallery floor are the
        // reflection showcase. A planar pass mirrors the camera across the
        // floor plane, and the screen-space trace covers everything else. The
        // extra HDR target is opt-in; mobile GPUs keep the feature available
        // but disabled at startup.
        reflections_enabled: !cfg!(any(target_os = "android", target_os = "ios")),
        reflection_intensity: 1.0,
        bloom_enabled: true,
        // The lit surfaces here reach a few units of radiance, not the dozens
        // an HDR light sprite would, so keep the threshold low enough to catch
        // the highlights around the lamps.
        bloom_threshold: 1.0,
        bloom_intensity: 1.0,
        light_glare: true,
        exposure: 1.0,
        contrast: 1.0,
        back_presses_to_exit: 3,
        ..AppSettings::default()
    };

    match App::new()
        // UI rendering has to be registered before the debug UI and before the
        // game modules so its resources and pre-game update phase exist.
        .add_module(ignit::ui_render::UiRenderModule::new(ui_text))
        // Installs the Rapier 3D world and its frame system. Registering it
        // before the scene module puts physics ahead of the exhibit driver.
        .add_module(PhysicsModule3D::new())
        // 2D renderer and physics power the playable 2D physics scene toggled
        // with Tab while the editor overlay is hidden.
        .add_module(ignit::app::Scene2DModule::new())
        .add_module(PhysicsModule2D::new())
        // Raycasts listener-to-emitter line of sight for audio occlusion.
        .add_module(PhysicsAudioOcclusion::new())
        .add_module(ProcgeoSceneModule)
        .add_module(ParticleModule)
        .add_module(BillboardModule)
        .add_module(DebugModule::new())
        // TransformDebug draws hierarchy links, named slots, and attachments;
        // toggle its categories in Quick Settings.
        .add_module(ignit::debug_render::TransformDebug::new())
        // PhysicsDebug3D draws collider, axis, contact, and sensor overlays for
        // the physics room; toggle them in Quick Settings.
        .add_module(PhysicsDebug3D::new())
        // AudioDebug draws the listener axes, emitter spheres, distance rings,
        // and zones; its categories are in Quick Settings too.
        .add_module(ignit::audio::AudioDebug::new())
        // F1 toggles the editor overlay; F2-F7 and F10 toggle its panel windows;
        // ` (or controller L1+R1) opens Quick Settings for every debug overlay
        // category.
        .add_module(ignit::debug_ui::DebugUiModule::new().without_toggle())
        // The editor opens the AIO scene and owns the debug panels.
        // shares the debug panels.
        .add_module(ignit::editor_app::EditorAppModule::new(
            ignit::editor_app::EditorAppSettings {
                title: NAME.to_string(),
                initial_document: Some("Scenes/procgeo_demo.ron".to_string()),
                toggle_key: Some(ignit::winit::keyboard::KeyCode::F1),
                start_visible: false,
                manage_debug_ui: true,
                ..Default::default()
            },
        ))
        // Tab toggles the in-game 2D physics showcase while the editor is
        // hidden; opening the editor returns to the 3D gallery first.
        .add_module(Aio2DSceneModule)
        .add_module(ignit::touch_ui::TouchUiModule)
        // Audio last: its system reads the final listener and emitter
        // transforms after gameplay and physics have written them.
        .add_module(ignit::audio::AudioModule::new())
        .liftoff(event_loop, app_settings)
    {
        Ok(()) => info!("Cleanly exited!"),
        Err(e) => error!("Runtime failure: {e:?}"),
    }
}

/// Frames to present before attaching the room labels, so their material
/// realization does not compete with startup and the first frame.
const LABEL_ATTACH_DELAY_FRAMES: u8 = 3;

/// Attaches room labels once their background atlas build completes.
struct AsyncRoomLabels {
    receiver: Option<Receiver<Vec<(Text, Billboard)>>>,
    delay_frames: u8,
    access: ComponentAccess,
}

impl AsyncRoomLabels {
    fn new(receiver: Receiver<Vec<(Text, Billboard)>>) -> Self {
        Self {
            receiver: Some(receiver),
            delay_frames: LABEL_ATTACH_DELAY_FRAMES,
            access: ComponentAccess::new()
                .writes::<Text>()
                .writes::<Billboard>(),
        }
    }
}

impl System for AsyncRoomLabels {
    fn name(&self) -> &str {
        "async_room_labels"
    }

    fn access(&self) -> &ComponentAccess {
        &self.access
    }

    fn run(&mut self, _world: &World, commands: &mut Commands) {
        if self.delay_frames > 0 {
            self.delay_frames -= 1;
            return;
        }

        let Some(receiver) = self.receiver.as_ref() else {
            return;
        };
        let labels = match receiver.try_recv() {
            Ok(labels) => labels,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => {
                error!("Room-label worker stopped before producing labels");
                self.receiver = None;
                return;
            }
        };
        self.receiver = None;

        let count = labels.len();
        for (text, billboard) in labels {
            commands.spawn_bundle((text, billboard));
        }
        info!("Attached {count} room labels from the background atlas build");
    }
}

// ── Audio room demo (R11) ─────────────────────────────────────────────

/// Orbits the R11 audio emitter and its beacon around the room.
struct AudioDemo {
    emitter: Entity,
    ping: Entity,
    light: Entity,
    time: f32,
    access: ComponentAccess,
}

impl AudioDemo {
    fn new(emitter: Entity, ping: Entity, light: Entity) -> Self {
        Self {
            emitter,
            ping,
            light,
            time: 0.0,
            access: ComponentAccess::new()
                .writes::<Position>()
                .writes::<LightDirty>(),
        }
    }
}

impl System for AudioDemo {
    fn name(&self) -> &str {
        "audio_demo"
    }

    fn access(&self) -> &ComponentAccess {
        &self.access
    }

    fn run(&mut self, world: &World, commands: &mut Commands) {
        let dt = world
            .get_resource::<DeltaTime>()
            .map_or(0.016, |delta| delta.0 as f32);
        self.time += dt;

        // R11 is the empty room at x: 25..35, z: -5..5.
        let center = Point3::new(30.0, 2.0, 0.0);
        let angle = self.time * 0.55;
        let position = Point3::new(
            center.x + angle.cos() * 2.6,
            center.y + (angle * 0.7).sin() * 0.35,
            center.z + angle.sin() * 2.6,
        );

        commands.attach_component(&self.emitter, Position(position));
        commands.attach_component(&self.ping, Position(position));
        commands.attach_component(&self.light, Position(position));
        commands.attach_component(&self.light, LightDirty(true));
    }
}

/// Refits resolved UI scene layers when the window size changes.
struct SceneUiLayerResize {
    access: ComponentAccess,
    layers: Vec<ignit::scene_document::SpawnedUiLayer>,
    last_size: Option<(u32, u32)>,
    base_order: i32,
}

impl SceneUiLayerResize {
    fn new(layers: Vec<ignit::scene_document::SpawnedUiLayer>, base_order: i32) -> Self {
        Self {
            access: ComponentAccess::new().reads::<ignit::ecs_bridge::WindowSize>(),
            layers,
            last_size: None,
            base_order,
        }
    }
}

impl System for SceneUiLayerResize {
    fn name(&self) -> &str {
        "sys_procgeo_scene_ui_layers"
    }

    fn access(&self) -> &ComponentAccess {
        &self.access
    }

    fn run(&mut self, world: &World, commands: &mut Commands) {
        let Some(window) = world.get_resource::<ignit::ecs_bridge::WindowSize>() else {
            return;
        };
        let size = (window.0.x, window.0.y);
        if size.0 == 0 || size.1 == 0 || self.last_size == Some(size) {
            return;
        }
        self.last_size = Some(size);
        let viewport = ignit::ui::UiRect::new(0.0, 0.0, size.0 as f32, size.1 as f32);
        for (index, layer) in self.layers.iter().enumerate() {
            let view = ignit::ui::UiView::fit_in(
                viewport,
                layer.reference_size,
                self.base_order.saturating_add(index as i32),
            );
            for root in &layer.roots {
                commands.attach_component(root, view);
            }
        }
    }
}

struct ProcgeoSceneModule;

// ── Light animation for shadow diagnosis ─────────────────────────────

struct LightAnimator {
    t: f32,
    access: ComponentAccess,
    entity: ignit::ecs::Entity,
    x: f32,
    z: f32,
}

impl LightAnimator {
    fn new(entity: ignit::ecs::Entity, x: f32, z: f32) -> Self {
        Self {
            t: 0.0,
            entity,
            x,
            z,
            access: ComponentAccess::new()
                .reads::<Position>()
                .writes::<Position>()
                .writes::<LightDirty>(),
        }
    }
}

impl System for LightAnimator {
    fn name(&self) -> &str {
        "light_animator"
    }
    fn access(&self) -> &ComponentAccess {
        &self.access
    }

    fn run(&mut self, world: &World, commands: &mut Commands) {
        let dt = world
            .get_resource::<ignit::ecs_bridge::DeltaTime>()
            .map(|d| d.0)
            .unwrap_or(0.016);
        self.t += dt as f32;
        let y = (self.t * 0.8).sin() * 2.0 + 7.0;
        let new_pos = Position(Point3::new(self.x, y, self.z));
        commands.detach_component::<Position>(&self.entity);
        commands.attach_component(&self.entity, new_pos);

        commands.detach_component::<LightDirty>(&self.entity);
        commands.attach_component(&self.entity, LightDirty(true));
    }
}

// ── 2D shape overlay ──────────────────────────────────────────────

struct ShapeOverlay {
    renderer: Renderer2D,
    camera_buffer: ignit::wgpu::Buffer,
    camera_bind_group: ignit::wgpu::BindGroup,
    vertices: Vec<Vertex2D>,
    /// Screen size (physical pixels) the vertices were last laid out for.
    ///
    /// Vertex positions are baked in absolute pixels (`cx = screen_w / 2.0`),
    /// so they must be regenerated whenever the screen size changes — e.g. on
    /// Android screen rotation — otherwise the shapes stay anchored to the
    /// old width while the projection follows the new one.
    last_layout_size: Option<(f32, f32)>,
}

impl ShapeOverlay {
    fn new(device: &ignit::wgpu::Device, format: ignit::wgpu::TextureFormat) -> Self {
        let renderer = Renderer2D::new(device, format);

        let camera_buffer = device.create_buffer(&ignit::wgpu::BufferDescriptor {
            label: Some("2D Camera Buffer"),
            size: std::mem::size_of::<Camera2DUniform>() as u64,
            usage: ignit::wgpu::BufferUsages::UNIFORM | ignit::wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let camera_bind_group = renderer.create_bind_group(device, &camera_buffer);

        Self {
            renderer,
            camera_buffer,
            camera_bind_group,
            vertices: Vec::new(),
            last_layout_size: None,
        }
    }

    fn layout_shapes(&mut self, screen_w: f32, screen_h: f32) {
        self.vertices.clear();
        let cx = screen_w / 2.0;
        let top = 15.0;

        // Green circle — left
        self.vertices
            .extend_from_slice(&ignit::twod::shape::generate_circle(
                [cx - 60.0, top + 15.0],
                20.0,
                24,
                [0.2, 0.8, 0.3, 0.85],
            ));

        // Blue triangle — center
        let tri = ignit::twod::shape::ShapeDescriptor::solid_triangle([0.3, 0.4, 0.9, 0.85]);
        let mut tri_verts = ignit::twod::shape::generate_shape_vertices(&tri, 40.0, 40.0);
        for v in &mut tri_verts {
            v.position[0] += cx - 20.0;
            v.position[1] += top + 5.0;
        }
        self.vertices.extend_from_slice(&tri_verts);

        // Red square — right
        let quad = ignit::twod::shape::ShapeDescriptor::solid_quad([0.9, 0.2, 0.2, 0.85]);
        let mut quad_verts = ignit::twod::shape::generate_shape_vertices(&quad, 40.0, 40.0);
        for v in &mut quad_verts {
            v.position[0] += cx + 25.0;
            v.position[1] += top + 10.0;
        }
        self.vertices.extend_from_slice(&quad_verts);

        self.last_layout_size = Some((screen_w, screen_h));
    }
}

impl LayerRenderer for ShapeOverlay {
    fn layer(&self) -> RenderLayer {
        RenderLayer::World2D
    }

    fn render(&mut self, ctx: RenderOverlayContext) {
        let (screen_w, screen_h) = ctx.screen_size;

        // `WindowSize` starts at (0, 0) until the first `Resized` arrives, and
        // a zero size would produce a NaN projection below.
        if screen_w <= 0.0 || screen_h <= 0.0 {
            return;
        }

        // Vertex positions are baked in absolute pixels, so re-layout whenever
        // the screen size changes (screen rotation, window resize, …).
        if self.last_layout_size != Some((screen_w, screen_h)) {
            self.layout_shapes(screen_w, screen_h);
        }
        if self.vertices.is_empty() {
            return;
        }

        let projection = [
            [2.0 / screen_w, 0.0, 0.0, 0.0],
            [0.0, -2.0 / screen_h, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [-1.0, 1.0, 0.0, 1.0],
        ];

        let uniform = Camera2DUniform {
            view_proj: projection,
            screen_size: [screen_w, screen_h],
            _padding: [0.0; 2],
        };

        let uniform_bytes = unsafe {
            std::slice::from_raw_parts(
                &uniform as *const Camera2DUniform as *const u8,
                std::mem::size_of::<Camera2DUniform>(),
            )
        };

        ctx.queue
            .write_buffer(&self.camera_buffer, 0, uniform_bytes);

        let Some(command_encoder) = ctx.encoder else {
            return;
        };

        {
            let mut render_pass =
                command_encoder.begin_render_pass(&ignit::wgpu::RenderPassDescriptor {
                    label: Some("2D Overlay Pass"),
                    color_attachments: &[Some(ignit::wgpu::RenderPassColorAttachment {
                        view: ctx.target_view,
                        resolve_target: None,
                        ops: ignit::wgpu::Operations {
                            load: ignit::wgpu::LoadOp::Load,
                            store: ignit::wgpu::StoreOp::Store,
                        },
                        depth_slice: None,
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });

            let byte_data = unsafe {
                std::slice::from_raw_parts(
                    self.vertices.as_ptr() as *const u8,
                    self.vertices.len() * std::mem::size_of::<Vertex2D>(),
                )
            };
            ctx.queue
                .write_buffer(self.renderer.vertex_buffer(), 0, byte_data);

            render_pass.set_pipeline(self.renderer.pipeline());
            render_pass.set_bind_group(0, &self.camera_bind_group, &[]);
            render_pass.set_vertex_buffer(0, self.renderer.vertex_buffer().slice(..));
            render_pass.draw(0..self.vertices.len() as u32, 0..1);
        }
    }
}

// ────────────────────────────────────────────────────────────────────

// Dynamic time-of-day sky. Uses the cheap in-place update path
// (`WorldEnvironment::update_sky_parameters`), so the descriptor is rewritten
// and realized every frame. Reflections on large polished surfaces need more
// resolution than the skybox used to; mobile keeps the cheaper cube.
const IS_MOBILE: bool = cfg!(any(target_os = "android", target_os = "ios"));
const DYNAMIC_SKY_CUBE_SIZE: u32 = if IS_MOBILE { 256 } else { 512 };
const DYNAMIC_SKY_MIP_LEVELS: u32 = 3;

impl Module for ProcgeoSceneModule {
    fn setup(
        &self,
        ecs: &mut World,
        _device: &ignit::wgpu::Device,
        _queue: &ignit::wgpu::Queue,
    ) -> Vec<Box<dyn System>> {
        // Spawn the camera in the central hallway, looking toward the
        // original room row. Turning around reveals the mirrored row.
        // Rotate +90° around Y so forward (+X) faces -Z (toward rooms)
        let rot = Quaternion::new(
            std::f32::consts::FRAC_1_SQRT_2,
            0.0,
            std::f32::consts::FRAC_1_SQRT_2,
            0.0,
        );
        let initial_mode = if IS_MOBILE {
            AioCameraMode::Freecam
        } else {
            AioCameraMode::ThirdPerson
        };
        let mut initial_look = Rotation(rot);
        if initial_mode == AioCameraMode::ThirdPerson {
            initial_look.rotate_pitch(Rad(-0.16));
        }
        let initial_camera_position = if initial_mode == AioCameraMode::ThirdPerson {
            third_person_camera_position(
                Point3::new(PLAYER_SPAWN_X, PLAYER_CENTER_Y, PLAYER_SPAWN_Z),
                initial_look,
                THIRD_PERSON_DISTANCE,
                None,
            )
        } else {
            Point3::new(0.0, 7.0, HALLWAY_MIRROR_Z + 2.0)
        };
        let camera = ecs.spawn_bundle((
            CameraDescriptor {
                label: "Default".into(),
                aspect: 16.0 / 9.0,
                fovy: Rad(std::f32::consts::FRAC_PI_4),
                projection_mode: Default::default(),
                ortho_height: 10.0,
                near: 0.1,
                far: 10000.0,
                global_gamma: 2.2,
            },
            Position(initial_camera_position),
            Rotation(initial_look.0),
        ));
        ecs.insert_resource(ActiveCamera(camera));
        ecs.insert_resource(CursorGrabConfig(true));
        ecs.insert_resource(CursorGrabState(true));

        // High-cost planar reflections for the polished marble floor and the
        // small vertical platinum mirror in R4. The marble hallway and the
        // R1/R6 gallery share the world-space plane y = 0, and the vertical
        // panel mirrors the R4 torus without relying on the environment probe.
        // Desktop only for the same reason as the screen-space trace.
        ecs.insert_resource(PlanarReflectionSettings {
            enabled: !cfg!(any(target_os = "android", target_os = "ios")),
            plane_point: [0.0, 0.0, 0.0],
            plane_normal: [0.0, 1.0, 0.0],
            extra_planes: vec![PlanarReflectionPlane {
                plane_point: [-17.6, 1.5, -1.8],
                plane_normal: [0.0, 0.0, 1.0],
                plane_tolerance: 0.05,
            }],
            ..PlanarReflectionSettings::default()
        });

        // Low-cost volumetrics showcase. The room spotlights and point lights
        // inject visible fog scattering while keeping the froxel grid at the
        // Low tier for the already busy all-in-one scene.
        ecs.insert_resource(VolumetricSettings {
            enabled: true,
            density: 0.0012,
            scattering: 1.0,
            extinction: 0.85,
            anisotropy: 0.35,
            height_base: 0.0,
            height_falloff: 0.25,
            height_density: 0.0035,
            ambient_color: [0.02, 0.03, 0.05],
            environment_intensity: 0.12,
            temporal_history: true,
            // Keep the indoor grid concentrated on the hallway and rooms;
            // a shorter range also reduces depth-slice flicker at Low quality.
            max_distance: 30.0,
            // The mobile froxel grid keeps the all-in-one scene usable on
            // Adreno and Mali while retaining the same volumetric look.
            quality: if cfg!(target_os = "android") {
                VolumetricQuality::Mobile
            } else {
                VolumetricQuality::Low
            },
        });

        // 2D shape overlay (draws on top of 3D scene; layout is regenerated
        // whenever the screen size changes, e.g. on screen rotation)
        // NOTE: ShapeOverlay is registered via register_overlays() below.

        // Dynamic procedural sky (in-place updates, cheap per frame).
        ecs.insert_resource(EnvironmentDescriptorResource(Some(
            WorldEnvironmentDescriptor::Generated {
                cube_face_size: DYNAMIC_SKY_CUBE_SIZE,
                sampling_type: SamplingType::GaussianBlur,
                custom_specular_mip_level_count: Some(DYNAMIC_SKY_MIP_LEVELS),
                parameters: Some(GeneratedSkyParameters::default()),
                dynamic: true,
            },
        )));
        ecs.insert_resource(SkyClock::default());

        // Volumetric cloud layer.
        ecs.insert_resource(CloudSettings::default());

        // Load scene from the unified scene document format (legacy
        // SceneBuilder files remain supported) and resolve any nested layers.
        let resolved_scene = match ignit::scene_document::resolve_scene_document_from_file_manager(
            "Scenes/procgeo_demo.ron",
        ) {
            Ok(resolved) => resolved,
            Err(e) => {
                let asset_root = std::env::current_dir().unwrap_or_default().join("Assets");
                error!(
                    "Failed to load scene: {e} (assets are resolved from {})",
                    asset_root.display()
                );
                return vec![
                    sys_camera_controller(),
                    sys_ortho_dolly(),
                    Box::new(CursorToggle::new(true)),
                ];
            }
        };
        let scene = match resolved_scene.document.as_scene_3d().cloned() {
            Some(scene) => scene,
            None => {
                error!("Scenes/procgeo_demo.ron is not a 3D scene document");
                return vec![
                    sys_camera_controller(),
                    sys_ortho_dolly(),
                    Box::new(CursorToggle::new(true)),
                ];
            }
        };

        // Build and spawn the authored first row (R1-R5) and the second-row
        // exhibits. Only R1-R5 shells are mirrored into R6-R10; R11 and the
        // physics gallery are authored in place, so they are not duplicated.
        let scene_nodes = spawn_scene_document(ecs, &scene);

        spawn_scene_colliders(ecs, &scene);

        // Block-compressed DDS showcase. This is the only in-tree consumer of
        // the `.dds` file path; it keeps the desktop BC upload and the mobile
        // fallback observable in the example.
        ecs.spawn_bundle((dds_showcase_billboard(),));

        // Custom material shader from the standalone example. R8 is one of the
        // empty mirrored shells, so it gets a dedicated exhibit in the middle
        // of the second row.
        let custom_material = Arc::new(MaterialShaderDescriptor {
            name: Some("AiO Custom RGB Cube".into()),
            nodes: &[
                "camera_uniform",
                "vertex_data_complex",
                "instance_data",
                "fragment_data",
            ],
            raw_source: Some(include_str!("custom_shader.wgsl").into()),
            vertex_stage_layouts: Some(vec![
                VertexStageLayout::ComplexVertexData,
                VertexStageLayout::InstanceData,
            ]),
            cast_shadows: false,
            receive_shadows: false,
            ..MaterialShaderDescriptor::default()
        });
        spawn_scene_model(
            ecs,
            "Custom Shader (R8)",
            box_(Vector3::new(2.4, 2.4, 2.4)),
            Arc::clone(&custom_material),
            Transform::new(
                Vector3::new(0.0, 1.5, HALLWAY_MIRROR_Z + 10.0),
                Quaternion::from_axis_angle(Vector3::unit_y(), Rad(0.55)),
                Vector3::new(1.0, 1.0, 1.0),
            ),
        );

        info!("Scene loaded with {} entities", scene.entities.len());

        // The physics room is a new second-row room beyond R10. The bodies
        // render through `ModelInstances`, so the driver below keeps those in
        // sync with the simulated poses.
        let player = spawn_player(ecs, &scene);
        let physics_gallery = spawn_physics_gallery(ecs, &scene, player);
        let groups_showcase = configure_groups_showcase(ecs, &scene_nodes);

        // The particle gallery extends the second row beyond the physics room
        // with embers, blended mist, and burst-driven stretched plasma.
        let _particle_exhibit = spawn_particle_exhibit(ecs);

        // Floating SDF labels for both room rows.
        //
        // Building the shared atlas is CPU-heavy enough to trip Android's ANR
        // watchdog on the main thread, so prepare the atlas and label meshes on
        // a worker and attach them once the app is already presenting frames.
        let (label_sender, label_receiver) = mpsc::channel();
        let async_room_labels: Option<Box<dyn System>> = match std::thread::Builder::new()
            .name("room-label-atlas".into())
            .spawn(move || {
                let started = std::time::Instant::now();
                let labels = build_room_labels();
                info!(
                    "Built {} room labels in {:?} on the room-label worker",
                    labels.len(),
                    started.elapsed()
                );
                let _ = label_sender.send(labels);
            }) {
            Ok(_) => Some(Box::new(AsyncRoomLabels::new(label_receiver))),
            Err(e) => {
                error!("Failed to start the room-label worker: {e}");
                None
            }
        };

        // Import every glTF model declared by the scene. The scene file owns
        // placement, including the two helmet instances and the three Foxes.
        if let Some(mut queue) = ecs.get_resource_mut::<ImportQueueResource>() {
            let imports = scene.model_imports();
            let count = imports.len();
            for import in imports {
                queue.push(ImportTask::GltfPlaced {
                    file_path: import.path,
                    task: GltfImport::WholeFile,
                    placements: import.placements,
                    material_overrides: import
                        .material_overrides
                        .into_iter()
                        .map(|entry| ignit::importer::ImportMaterialOverride {
                            part: entry.part,
                            slot: entry.slot,
                            material: entry.material,
                        })
                        .collect(),
                });
            }
            info!("Queued {count} scene model imports");
        }

        // ════════════════════════════════════════════════════════════
        // R3 — moving spot light over the small object cluster.
        // Keep the light inside the room so the inverse-square falloff
        // still reaches the floor and back wall. The old hallway position
        // put the objects at the edge of the default 10 unit range, which
        // made the light and its shadows effectively invisible.
        // ════════════════════════════════════════════════════════════
        let spot_pos = Point3::new(0.0, 7.0, 2.0);
        let target = Point3::new(0.0, 0.0, -2.0);
        let dir = (target - spot_pos).normalize();
        let spot_light = ecs.spawn_bundle((
            LightDescriptor::new_spot(
                Vector3::new(1.0, 1.0, 1.0),
                150.0,
                Vector3::new(dir.x, dir.y, dir.z),
                0.1,
                0.44, // inner/outer ~6°/~25°
            )
            .with_range(16.0),
            Position(spot_pos),
            LightDirty(true),
            ShadowCaster {
                cascade_count: 0,
                bias: 0.0002,
                ..Default::default()
            },
        ));

        // ── R1/R2 — one central omni light per material gallery ─────
        for room_x in [-20.0, -10.0f32] {
            ecs.spawn_bundle((
                LightDescriptor::new_point(Vector3::new(1.0, 1.0, 1.0), 50.0),
                Position(Point3::new(room_x, 5.0, 0.0)),
                LightDirty(true),
                ShadowCaster {
                    bias: 0.0002,
                    ..Default::default()
                },
            ));
        }

        // ── R4 — static spot ring around the helmet ─────────────────
        let helmet_10 = Point3::new(10.0, 2.2, 0.0);
        for angle in [0.0, 2.1, 4.2f32] {
            let (s, c) = angle.sin_cos();
            let lpos = Point3::new(helmet_10.x + c * 3.0, 4.0, helmet_10.z + s * 3.0);
            let d = (helmet_10 - lpos).normalize();
            ecs.spawn_bundle((
                LightDescriptor::new_spot(
                    Vector3::new(1.0, 0.9, 0.8),
                    30.0,
                    Vector3::new(d.x, d.y, d.z),
                    0.1,
                    0.44,
                ),
                Position(lpos),
                LightDirty(true),
                ShadowCaster {
                    cascade_count: 0,
                    bias: 0.0002,
                    ..Default::default()
                },
            ));
        }

        // ── R5 — colourful omni ring around the second helmet ───────
        let helmet_20 = Point3::new(20.0, 2.2, 0.0);
        let colors: [Vector3<_>; 8] = [
            Vector3::new(1.0, 0.2, 0.2),
            Vector3::new(1.0, 0.6, 0.1),
            Vector3::new(1.0, 1.0, 0.2),
            Vector3::new(0.2, 1.0, 0.2),
            Vector3::new(0.2, 0.6, 1.0),
            Vector3::new(0.4, 0.2, 1.0),
            Vector3::new(1.0, 0.2, 1.0),
            Vector3::new(1.0, 0.9, 0.8),
        ];
        for (i, color) in colors.into_iter().enumerate() {
            let angle = std::f32::consts::TAU * i as f32 / 8.0;
            let (s, c) = angle.sin_cos();
            let lpos = Point3::new(helmet_20.x + c * 3.0, 4.0, helmet_20.z + s * 3.0);
            ecs.spawn_bundle((
                LightDescriptor::new_point(color, 30.0),
                Position(lpos),
                LightDirty(true),
            ));
        }

        // ── R6 — soft omni light behind the blended panes ───────────
        ecs.spawn_bundle((
            LightDescriptor::new_point(Vector3::new(1.0, 0.95, 0.9), 40.0),
            Position(Point3::new(-20.0, 4.0, 20.0)),
            LightDirty(true),
            ShadowCaster {
                bias: 0.0002,
                ..Default::default()
            },
        ));

        // ── R6 — hallway-side fill so the blended panes stay legible
        // when viewed from the room entrance. The original light sits
        // behind the panes; without a front light their faces go dark.
        ecs.spawn_bundle((
            LightDescriptor::new_point(Vector3::new(1.0, 0.95, 0.9), 30.0),
            Position(Point3::new(-20.0, 3.5, 16.2)),
            LightDirty(true),
        ));

        // ── R8 — soft omni light over the custom shader exhibit ─────
        ecs.spawn_bundle((
            LightDescriptor::new_point(Vector3::new(0.8, 0.9, 1.0), 40.0),
            Position(Point3::new(0.0, 5.5, 18.0)),
            LightDirty(true),
        ));

        // ── R9 — shadow-casting omni light over the Fox gallery ─────
        // The foxes are the only animated models in the scene. Without a
        // shadow caster here the room is lit but the animals have no contact
        // shadows, which makes the animation look like it floats.
        ecs.spawn_bundle((
            LightDescriptor::new_point(Vector3::new(1.0, 0.98, 0.92), 40.0),
            Position(Point3::new(10.0, 5.5, 20.0)),
            LightDirty(true),
            ShadowCaster {
                bias: 0.0002,
                ..Default::default()
            },
        ));

        // ── Physics gallery — shadow-casting key light ──────────────
        // The falling crates and bouncing balls only read as 3D when their
        // contact shadows are visible on the floor.
        ecs.spawn_bundle((
            LightDescriptor::new_point(Vector3::new(1.0, 0.97, 0.9), 55.0),
            Position(Point3::new(30.0, 5.5, 20.0)),
            LightDirty(true),
            ShadowCaster {
                bias: 0.0002,
                ..Default::default()
            },
        ));

        // ── Groups & Slots room — shadow-casting key light ──────────
        ecs.spawn_bundle((
            LightDescriptor::new_point(Vector3::new(0.82, 0.88, 1.0), 50.0),
            Position(Point3::new(50.0, 5.5, 20.0)),
            LightDirty(true),
            ShadowCaster {
                bias: 0.0002,
                ..Default::default()
            },
        ));

        // ── R7 — shadow-casting spot across the AA staircase ────────
        let r7_pos = Point3::new(-10.0, 8.0, 16.0);
        let r7_target = Point3::new(-10.0, 0.5, 22.0);
        let r7_dir = (r7_target - r7_pos).normalize();
        ecs.spawn_bundle((
            LightDescriptor::new_spot(
                Vector3::new(1.0, 1.0, 1.0),
                60.0,
                Vector3::new(r7_dir.x, r7_dir.y, r7_dir.z),
                0.1,
                0.44,
            ),
            Position(r7_pos),
            LightDirty(true),
            ShadowCaster {
                cascade_count: 0,
                bias: 0.0002,
                ..Default::default()
            },
        ));

        // A slow vertical sweep keeps the spot inside the room and makes the
        // moving object shadows easy to read.
        let moving_spot = LightAnimator::new(spot_light, 0.0, 2.0);

        // Low-intensity directional fill light for scene-wide diffuse lighting
        ecs.spawn_bundle((
            LightDescriptor::new_directional(
                Vector3::new(0.0, -0.6, -0.8), // emission direction (shader negates -> light from above)
                Vector3::new(1.0, 0.88, 0.65), // subtle warm white
                0.25,
            ),
            Position(Point3::new(0.0, 0.0, 0.0)),
            LightDirty(true),
        ));

        // ── R11 — audio room ────────────────────────────────────────
        // A looping HRTF spatial ambience orbits a bluish beacon. Walk into
        // the room and the source pans around the listener with binaural
        // front/back and elevation cues; entering also fires a one-shot chime
        // through an AudioEvent with the non-HRTF panning path. A second
        // looping HRTF source shares the beacon and plays short broadband
        // clicks (`Audio/hrtf_ping.wav`) so front/back and elevation cues are
        // easy to hear on headphones.
        let audio_emitter = ecs.spawn_bundle((
            AudioSource::new("Audio/room_ambience.wav")
                .on_bus(AudioBusId::Ambient)
                .with_settings(
                    PlaybackSettings::new()
                        .with_looping(true)
                        .with_volume(0.5)
                        .with_distances(1.5, 16.0)
                        .with_hrtf(HrtfSettings::new().with_enabled(true)),
                ),
            Position(Point3::new(30.0, 2.0, 0.0)),
        ));
        let audio_ping = ecs.spawn_bundle((
            AudioSource::new("Audio/hrtf_ping.wav")
                .on_bus(AudioBusId::Sfx)
                .with_settings(
                    PlaybackSettings::new()
                        .with_looping(true)
                        .with_volume(0.35)
                        .with_distances(1.5, 16.0)
                        .with_hrtf(
                            HrtfSettings::new()
                                .with_enabled(true)
                                .with_quality(HrtfQuality::High),
                        ),
                ),
            Position(Point3::new(30.0, 2.0, 0.0)),
        ));
        let audio_light = ecs.spawn_bundle((
            LightDescriptor::new_point(Vector3::new(0.35, 0.65, 1.0), 18.0),
            Position(Point3::new(30.0, 2.0, 0.0)),
            LightDirty(true),
        ));
        ecs.spawn_bundle((
            AudioZone {
                shape: AudioZoneShape::Box {
                    half_extents: Vector3::new(5.0, 5.0, 5.0),
                },
                priority: 0,
                acoustics: AudioZoneAcoustics::Hall,
                isolation: 0.55,
                audible_outside: true,
                enabled: true,
            },
            AudioZoneTrigger {
                clip: "Audio/room_enter.wav".into(),
                bus: AudioBusId::Sfx,
                mode: AudioZoneTriggerMode::EveryEnter,
                volume: 0.85,
                cooldown: 0.5,
            },
            Position(Point3::new(30.0, 5.0, 0.0)),
        ));

        let viewport = ecs
            .get_resource::<ignit::ecs_bridge::WindowSize>()
            .map(|window| (window.0.x, window.0.y))
            .filter(|(width, height)| *width > 0 && *height > 0)
            .map(|(width, height)| ignit::ui::UiRect::new(0.0, 0.0, width as f32, height as f32))
            .unwrap_or_else(|| ignit::ui::UiRect::new(0.0, 0.0, 1440.0, 900.0));
        let scene_ui_layers = match ignit::scene_document::spawn_resolved_ui_layers(
            ecs,
            &resolved_scene,
            "procgeo_ui_layers",
            "procgeo_layer_",
            viewport,
            10,
        ) {
            Ok(layers) => layers,
            Err(error) => {
                error!("Failed to spawn scene UI layers: {error}");
                Vec::new()
            }
        };
        let mut systems = vec![
            sys_camera_controller(),
            sys_ortho_dolly(),
            Box::new(CursorToggle::new(true)),
            Box::new(AioPlayerController::new(
                player,
                camera,
                initial_mode,
                initial_look,
            )),
            Box::new(moving_spot),
            Box::new(PhysicsGalleryDriver::new(physics_gallery)),
            Box::new(GroupsShowcaseDriver::new(groups_showcase)),
            Box::new(AudioDemo::new(audio_emitter, audio_ping, audio_light)),
        ];
        if !scene_ui_layers.is_empty() {
            systems.push(Box::new(SceneUiLayerResize::new(scene_ui_layers, 10)));
        }
        if let Some(async_room_labels) = async_room_labels {
            systems.push(async_room_labels);
        }
        systems
    }

    fn register_overlays(
        &self,
        ecs: &mut World,
        layer_renderers: &mut Vec<Box<dyn LayerRenderer>>,
    ) {
        let format = ecs
            .get_resource::<ignit::ecs_bridge::SurfaceFormatResource>()
            .map(|f| f.0)
            .unwrap_or(ignit::wgpu::TextureFormat::Bgra8UnormSrgb);

        let device = match ecs.get_resource::<ignit::ecs_bridge::DeviceResource>() {
            Some(d) => d,
            None => {
                ignit::logging::warn!(
                    "ProcgeoSceneModule: no DeviceResource, skipping overlay registration"
                );
                return;
            }
        };

        let overlay = ShapeOverlay::new(&device.0, format);
        layer_renderers.push(Box::new(overlay));
    }
}
