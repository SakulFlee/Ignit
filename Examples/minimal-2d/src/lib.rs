//! A small 2D physics showcase.
//!
//! The scene keeps the rendered [`Shape2D`] as the visual source of truth and
//! lets [`PhysicsModule2D`] derive colliders from it. A kinematic character
//! walks with A/D, jumps with Space, and crosses a sensor that changes colour
//! while it is inside. Falling shapes settle into a stack; the demo driver
//! drops them again every few seconds.
//!
//! Press **`** (or controller **L1+R1**) to open Quick Settings and toggle the
//! collider, axis, contact, and sensor overlay categories.

use std::sync::Arc;

use ignit::app::input::InputButton;
use ignit::app::{App, AppSettings, Module, Scene2DModule};
use ignit::cgmath::{Point2, Vector2, Vector3};
use ignit::ecs::{Commands, ComponentAccess, Entity, Events, System, World};
use ignit::ecs_bridge::{
    ActiveCamera2D, Camera2DComponent, DeltaTime, EnvironmentDescriptorResource, InputSnapshot,
    Shape2D, Transform2D,
};
use ignit::logging::{self, error, info};
use ignit::particles::{
    ColorGradient, EmitterShape, FloatRange, ParticleBlendMode, ParticleDimension, ParticleEffect,
    ParticleEmitter, ParticleMaterial, ParticleModule,
};
use ignit::physics::{CollisionPhase, PhysicsPose2D};
use ignit::physics_2d::{
    CharacterController2D, CharacterState2D, Collider2D, CollisionEvent2D, JumpRequest2D,
    PhysicsDebug2D, PhysicsDebugSettings2D, PhysicsModule2D, RigidBody2D, TeleportRequest2D,
};
use ignit::resources::WorldEnvironmentDescriptor;
use ignit::twod::Camera2D;
use ignit::winit::keyboard::{KeyCode, PhysicalKey};

/// Cargo package name used as the window title.
pub const NAME: &str = env!("CARGO_PKG_NAME");

const FLOOR_Y: f32 = -3.3;
const HALF_WIDTH: f32 = 7.0;
const RESET_SECONDS: f32 = 6.0;

/// Starts the 2D physics showcase on the current platform.
#[ignit::main]
pub fn entrypoint(
    event_loop_result: Result<
        ignit::winit::event_loop::EventLoop<()>,
        ignit::winit::error::EventLoopError,
    >,
) {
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
        // Physics before the scene module: its system runs before the demo
        // controller writes the next frame's intent.
        .add_module(PhysicsModule2D::new())
        .add_module(Scene2DModule::new())
        .add_module(GameModule)
        .add_module(ParticleModule)
        // Quick Settings (` or L1+R1) exposes the collider, axis, contact, and
        // sensor overlay categories.
        .add_module(PhysicsDebug2D::new())
        // F1 toggles the editor overlay; the editor owns the debug panels.
        .add_module(ignit::debug_ui::DebugUiModule::new().without_toggle())
        .add_module(ignit::editor_app::EditorAppModule::new(
            ignit::editor_app::EditorAppSettings {
                title: NAME.to_string(),
                scene_path: None,
                ui_path: None,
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

/// Entities the demo controller drives.
struct DemoState {
    character: Entity,
    trigger: Entity,
    resets: Vec<(Entity, PhysicsPose2D)>,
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

        // World-2D uses metres and +Y up. A zoom of 72 shows roughly 11 x 8
        // world units at 800 x 600, with the camera slightly above the floor.
        let camera = ecs.spawn_entity();
        ecs.attach_component(
            &camera,
            Camera2DComponent(Camera2D::orthographic_at(Point2::new(0.0, 0.3), 72.0)),
        )
        .unwrap();
        ecs.insert_resource(ActiveCamera2D(camera));

        // The overlay starts enabled, so the first launch already shows the
        // collider and contact state; Quick Settings can toggle it.
        ecs.insert_resource(PhysicsDebugSettings2D {
            enabled: true,
            ..PhysicsDebugSettings2D::default()
        });

        let state = spawn_physics_demo(ecs);
        vec![
            Box::new(PhysicsDemoController::new(state.character, state.trigger)),
            Box::new(PhysicsDemoDriver::new(state)),
        ]
    }
}

/// Builds the static level, the falling props, the character, and the trigger.
fn spawn_physics_demo(ecs: &mut World) -> DemoState {
    // Floor and side walls: fixed bodies with colliders derived from the
    // rendered quads. Their transforms are never written back.
    spawn_static_quad(
        ecs,
        "Floor",
        Transform2D::from_translation(Vector2::new(0.0, FLOOR_Y)),
        Vector2::new(HALF_WIDTH * 2.0, 0.5),
        [0.18, 0.2, 0.24, 1.0],
    );
    spawn_static_quad(
        ecs,
        "Left Wall",
        Transform2D::from_translation(Vector2::new(-HALF_WIDTH, 0.5)),
        Vector2::new(0.5, 8.0),
        [0.18, 0.2, 0.24, 1.0],
    );
    spawn_static_quad(
        ecs,
        "Right Wall",
        Transform2D::from_translation(Vector2::new(HALF_WIDTH, 0.5)),
        Vector2::new(0.5, 8.0),
        [0.18, 0.2, 0.24, 1.0],
    );

    // A sloped shelf shows that colliders follow rotation as well as position.
    spawn_static_quad(
        ecs,
        "Ramp",
        Transform2D {
            rotation: -0.35,
            ..Transform2D::from_translation(Vector2::new(-4.6, -1.3))
        },
        Vector2::new(2.8, 0.35),
        [0.28, 0.32, 0.4, 1.0],
    );

    let mut resets = Vec::new();

    // A five-box tower. Each box starts slightly offset so it settles with a
    // tiny lean instead of looking mechanically perfect.
    for level in 0..5 {
        let position = Vector2::new(-3.3 + level as f32 * 0.03, -2.25 + level as f32 * 0.74);
        let pose = PhysicsPose2D::from_position(Point2::new(position.x, position.y));
        let entity = spawn_dynamic_quad(
            ecs,
            &format!("Crate {level}"),
            position,
            0.7,
            [0.92, 0.55, 0.18, 1.0],
        );
        resets.push((entity, pose));
    }

    // Falling balls with different restitution, dropped out of phase.
    for (index, (x, y)) in [(-0.8, 3.0), (0.4, 4.0), (1.4, 3.5)]
        .into_iter()
        .enumerate()
    {
        let pose = PhysicsPose2D::from_position(Point2::new(x, y));
        let entity = spawn_dynamic_circle(
            ecs,
            &format!("Ball {index}"),
            Vector2::new(x, y),
            0.32,
            [0.2, 0.75, 0.85, 1.0],
            0.65,
        );
        resets.push((entity, pose));
    }

    // A 2D torch-like particle emitter above the trigger shows the shared
    // particle simulation rendered through the world-2D layer.
    let ember_effect = ParticleEffect {
        label: "2D Embers".into(),
        capacity: 256,
        dimension: ParticleDimension::Scene2D,
        material: ParticleMaterial {
            blend_mode: ParticleBlendMode::Additive,
            tint: [0.35, 0.85, 1.0, 0.8],
            ..Default::default()
        },
        shape: EmitterShape::Circle { radius: 0.12 },
        emission: ignit::particles::ParticleEmission {
            rate: 28.0,
            ..Default::default()
        },
        lifetime: FloatRange::new(0.7, 1.4),
        speed: FloatRange::new(0.4, 1.0),
        size: FloatRange::new(0.05, 0.11),
        velocity_direction: Vector3::new(0.0, 1.0, 0.0),
        velocity_spread: 0.5,
        color_over_lifetime: ColorGradient::linear([0.35, 0.85, 1.0, 1.0], [0.15, 0.25, 0.8, 0.0]),
        acceleration: Vector3::new(0.0, 0.6, 0.0),
        drag: 0.35,
        sort_order: 5.0,
        seed: 0x2D_1234,
        ..Default::default()
    };
    ecs.spawn_bundle((
        Transform2D::from_translation(Vector2::new(5.3, -0.5)),
        ParticleEmitter::new(Arc::new(ember_effect)),
    ));

    // The character is kinematic: the controller resolves slopes and steps,
    // and the solver lets it push dynamic props around.
    let character = ecs.spawn_entity();
    ecs.attach_component(
        &character,
        Transform2D::from_translation(Vector2::new(3.0, -2.2)),
    )
    .unwrap();
    ecs.attach_component(
        &character,
        Shape2D::quad(Vector2::new(0.72, 1.3), [0.95, 0.85, 0.25, 1.0]).with_z(10.0),
    )
    .unwrap();
    ecs.attach_component(&character, RigidBody2D::kinematic())
        .unwrap();
    ecs.attach_component(
        &character,
        CharacterController2D::new()
            .with_jump_speed(6.0)
            .with_slopes(50.0, 40.0),
    )
    .unwrap();
    ecs.attach_component(&character, CharacterState2D::default())
        .unwrap();

    // A sensor volume. It has a fixed body so the solver treats it as a static
    // trigger, and `as_sensor` makes the pair report events without colliding.
    let trigger = ecs.spawn_entity();
    ecs.attach_component(
        &trigger,
        Transform2D::from_translation(Vector2::new(5.3, -1.8)),
    )
    .unwrap();
    ecs.attach_component(
        &trigger,
        Shape2D::quad(Vector2::new(1.6, 2.4), [0.25, 0.45, 0.65, 0.45]).with_z(1.0),
    )
    .unwrap();
    ecs.attach_component(&trigger, RigidBody2D::fixed())
        .unwrap();
    ecs.attach_component(
        &trigger,
        Collider2D::new(ignit::twod::ColliderShape::Cuboid {
            half_extents: Vector2::new(0.8, 1.2),
        })
        .as_sensor(),
    )
    .unwrap();

    info!("Created 2D physics demo with 8 props and a character");
    DemoState {
        character,
        trigger,
        resets,
    }
}

fn spawn_static_quad(
    ecs: &mut World,
    _label: &str,
    transform: Transform2D,
    size: Vector2<f32>,
    color: [f32; 4],
) -> Entity {
    let entity = ecs.spawn_entity();
    ecs.attach_component(&entity, transform).unwrap();
    ecs.attach_component(&entity, Shape2D::quad(size, color))
        .unwrap();
    ecs.attach_component(&entity, RigidBody2D::fixed()).unwrap();
    entity
}

fn spawn_dynamic_quad(
    ecs: &mut World,
    _label: &str,
    position: Vector2<f32>,
    size: f32,
    color: [f32; 4],
) -> Entity {
    let entity = ecs.spawn_entity();
    ecs.attach_component(&entity, Transform2D::from_translation(position))
        .unwrap();
    ecs.attach_component(&entity, Shape2D::quad(Vector2::new(size, size), color))
        .unwrap();
    ecs.attach_component(&entity, RigidBody2D::dynamic().with_damping(0.05, 0.2))
        .unwrap();
    entity
}

fn spawn_dynamic_circle(
    ecs: &mut World,
    _label: &str,
    position: Vector2<f32>,
    radius: f32,
    color: [f32; 4],
    restitution: f32,
) -> Entity {
    let entity = ecs.spawn_entity();
    ecs.attach_component(&entity, Transform2D::from_translation(position))
        .unwrap();
    ecs.attach_component(&entity, Shape2D::circle(radius, color))
        .unwrap();
    ecs.attach_component(&entity, RigidBody2D::dynamic())
        .unwrap();
    ecs.attach_component(
        &entity,
        Collider2D::new(ignit::twod::ColliderShape::Ball { radius })
            .with_restitution(restitution)
            .with_friction(0.4),
    )
    .unwrap();
    entity
}

/// Reads the keyboard and writes the character's movement intent.
struct PhysicsDemoController {
    character: Entity,
    trigger: Entity,
    jump_was_pressed: bool,
    inside_trigger: bool,
    access: ComponentAccess,
}

impl PhysicsDemoController {
    fn new(character: Entity, trigger: Entity) -> Self {
        Self {
            character,
            trigger,
            jump_was_pressed: false,
            inside_trigger: false,
            access: ComponentAccess::new()
                .reads::<InputSnapshot>()
                .reads::<Events<CollisionEvent2D>>()
                .writes::<CharacterController2D>()
                .writes::<JumpRequest2D>()
                .writes::<Shape2D>(),
        }
    }
}

impl System for PhysicsDemoController {
    fn name(&self) -> &str {
        "physics_demo_controller"
    }

    fn access(&self) -> &ComponentAccess {
        &self.access
    }

    fn run(&mut self, world: &World, commands: &mut Commands) {
        let mut velocity = 0.0;
        let mut jump_pressed = false;

        if let Some(input) = world.get_resource::<InputSnapshot>() {
            let pressed = |key: KeyCode| {
                input
                    .0
                    .button_state_any(&InputButton::Keyboard(PhysicalKey::Code(key)))
                    .map(|(_, pressed)| pressed)
                    .unwrap_or(false)
            };

            if pressed(KeyCode::KeyA) || pressed(KeyCode::ArrowLeft) {
                velocity -= 4.5;
            }
            if pressed(KeyCode::KeyD) || pressed(KeyCode::ArrowRight) {
                velocity += 4.5;
            }
            jump_pressed = pressed(KeyCode::Space);
        }

        let controllers = world.get_component_store::<CharacterController2D>();
        if let Some(controller) = controllers
            .as_ref()
            .and_then(|store| store.get_component(self.character.index))
            .copied()
        {
            let mut updated = controller;
            updated.desired_velocity.x = velocity;
            commands.attach_component(&self.character, updated);
        }

        if jump_pressed && !self.jump_was_pressed {
            commands.attach_component(&self.character, JumpRequest2D);
        }
        self.jump_was_pressed = jump_pressed;

        // Collision events describe this frame only. A start inside the sensor
        // latches the triggered colour; a stop clears it.
        if let Some(events) = world.get_resource::<Events<CollisionEvent2D>>() {
            for event in events.read() {
                if !event.sensor || !event.involves(self.trigger) {
                    continue;
                }
                self.inside_trigger = event.phase == CollisionPhase::Started;
            }
        }

        let shapes = world.get_component_store::<Shape2D>();
        if let Some(shape) = shapes
            .as_ref()
            .and_then(|store| store.get_component(self.trigger.index))
        {
            let mut updated = shape.clone();
            updated.descriptor.color = if self.inside_trigger {
                [0.95, 0.35, 0.3, 0.6]
            } else {
                [0.25, 0.45, 0.65, 0.45]
            };
            commands.attach_component(&self.trigger, updated);
        }
    }
}

/// Drops the props back to their starting heights every few seconds.
struct PhysicsDemoDriver {
    state: DemoState,
    elapsed: f32,
    access: ComponentAccess,
}

impl PhysicsDemoDriver {
    fn new(state: DemoState) -> Self {
        Self {
            state,
            elapsed: 0.0,
            access: ComponentAccess::new().writes::<TeleportRequest2D>(),
        }
    }
}

impl System for PhysicsDemoDriver {
    fn name(&self) -> &str {
        "physics_demo_driver"
    }

    fn access(&self) -> &ComponentAccess {
        &self.access
    }

    fn run(&mut self, world: &World, commands: &mut Commands) {
        let dt = world
            .get_resource::<DeltaTime>()
            .map_or(0.0, |delta| delta.0 as f32);
        self.elapsed += dt;
        if self.elapsed < RESET_SECONDS {
            return;
        }
        self.elapsed = 0.0;

        for (entity, pose) in &self.state.resets {
            commands.attach_component(entity, TeleportRequest2D::new(*pose));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ignit::physics_2d::{PhysicsSystem2D, PhysicsWorld2D};

    fn demo_world() -> (World, DemoState) {
        let mut world = World::new();
        world.insert_resource(PhysicsWorld2D::new());
        world.insert_resource(Events::<CollisionEvent2D>::new());
        world.insert_resource(DeltaTime(1.0 / 60.0));
        let state = spawn_physics_demo(&mut world);
        (world, state)
    }

    #[test]
    fn props_fall_and_settle_on_the_floor() {
        let (mut world, state) = demo_world();
        let mut physics = PhysicsSystem2D::new();

        for _ in 0..360 {
            let mut commands = Commands::new();
            physics.run(&world, &mut commands);
            commands.flush(&mut world).expect("physics flush");
        }

        let transforms = world
            .get_component_store::<Transform2D>()
            .expect("transform store");
        for (entity, _) in &state.resets {
            let y = transforms
                .get_component(entity.index)
                .expect("prop transform")
                .position
                .y;
            assert!(y > FLOOR_Y, "prop fell through the floor: {y}");
        }

        let character = transforms
            .get_component(state.character.index)
            .expect("character transform");
        assert!(character.position.y > FLOOR_Y, "character fell through");
    }

    #[test]
    fn a_jump_request_is_consumed_by_the_character() {
        let (mut world, state) = demo_world();
        let mut physics = PhysicsSystem2D::new();

        for _ in 0..30 {
            let mut commands = Commands::new();
            physics.run(&world, &mut commands);
            commands.flush(&mut world).expect("physics flush");
        }

        let grounded = {
            let states = world.get_component_store::<CharacterState2D>();
            states
                .as_ref()
                .and_then(|store| store.get_component(state.character.index))
                .is_some_and(|state| state.grounded)
        };
        assert!(grounded, "the character should settle on the floor");

        let mut commands = Commands::new();
        commands.attach_component(&state.character, JumpRequest2D);
        commands.flush(&mut world).expect("jump attach");

        for _ in 0..12 {
            let mut commands = Commands::new();
            physics.run(&world, &mut commands);
            commands.flush(&mut world).expect("physics flush");
        }

        let transforms = world.get_component_store::<Transform2D>();
        let transform = transforms
            .as_ref()
            .and_then(|store| store.get_component(state.character.index))
            .expect("character transform");
        assert!(
            transform.position.y > -2.0,
            "the jump did not lift the character: {}",
            transform.position.y
        );
    }

    #[test]
    fn the_sensor_reports_an_entity_pair() {
        let (mut world, state) = demo_world();
        let mut physics = PhysicsSystem2D::new();

        // Drop a prop directly into the trigger. A dynamic body stays where the
        // teleport puts it for this step; the character controller can resolve
        // itself out of the volume before the broad phase sees it.
        let prop = state.resets[5].0;
        let mut commands = Commands::new();
        commands.attach_component(
            &prop,
            TeleportRequest2D::from_position(Vector2::new(5.3, -1.8)),
        );
        commands.flush(&mut world).expect("teleport");

        let mut seen = false;
        for _ in 0..20 {
            let mut commands = Commands::new();
            physics.run(&world, &mut commands);
            commands.flush(&mut world).expect("physics flush");

            let events = world
                .get_resource::<Events<CollisionEvent2D>>()
                .expect("collision events");
            seen |= events
                .read()
                .any(|event| event.sensor && event.involves(state.trigger));
        }

        assert!(seen, "the trigger never reported a sensor collision");
    }
}
