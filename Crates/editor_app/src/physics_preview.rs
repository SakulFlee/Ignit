//! Optional isolated 2D physics simulation preview for the scene editor.
//!
//! The preview owns a private `PhysicsWorld2D` and never inserts rigid-body
//! components into the host ECS. Simulation poses are written only to the
//! editor's preview `Transform2D` components, so authored scene data and host
//! gameplay physics stay untouched.

use ignit_ecs::{Entity, World};

/// Whether live 2D physics preview is compiled into this build.
pub(crate) const fn available() -> bool {
    cfg!(feature = "physics2d")
}

/// Returns the preview entity associated with each simulated scene shape.
pub(crate) fn reset_preview(
    world: &mut World,
    entities: &[Entity],
    scene: &ignit_2d::Scene2D,
    playing: bool,
) {
    #[cfg(feature = "physics2d")]
    {
        use ignit_physics::FixedStep;
        use ignit_physics_2d::{Collider2D, PhysicsWorld2D, RigidBody2D};

        let mut physics = PhysicsWorld2D::new();
        if let Some(settings) = &scene.physics {
            physics.set_gravity(cgmath::Vector2::new(
                settings.gravity[0],
                settings.gravity[1],
            ));
            physics.set_pixels_per_meter(settings.pixels_per_meter);
            *physics.clock_mut() = FixedStep::new(settings.rate_hz);
        } else {
            *physics.clock_mut() = FixedStep::new(ignit_2d::DEFAULT_SCENE_2D_RATE_HZ);
            physics.set_pixels_per_meter(ignit_2d::DEFAULT_SCENE_2D_PIXELS_PER_METER);
        }
        let mut simulated = Vec::new();
        for (shape, entity) in scene.shapes.iter().zip(entities.iter().copied()) {
            let Some(physics_decl) = &shape.physics else {
                continue;
            };
            let world_transform = scene.shape_world_transform(shape);
            let pose = ignit_physics::PhysicsPose2D::new(
                cgmath::Point2::new(world_transform.position[0], world_transform.position[1]),
                world_transform.rotation,
            );
            let body = RigidBody2D::from_scene_2d(physics_decl);
            if physics.insert_body(entity, &body, pose).is_none() {
                continue;
            }
            physics.attach_collider(entity, &Collider2D::from_scene_2d(physics_decl, shape));
            simulated.push(entity);
        }
        let _ = playing;
        if let Some(mut runtime) = world.get_resource_mut::<PreviewPhysicsRuntime>() {
            runtime.world = Some(physics);
            runtime.entities = simulated;
        } else {
            world.insert_resource(PreviewPhysicsRuntime {
                world: Some(physics),
                entities: simulated,
            });
        }
    }
    #[cfg(not(feature = "physics2d"))]
    {
        let _ = (world, entities, scene, playing);
    }
}

/// Clears the preview simulation and restores authored preview transforms.
pub(crate) fn clear_preview(world: &mut World) {
    #[cfg(feature = "physics2d")]
    if let Some(mut runtime) = world.get_resource_mut::<PreviewPhysicsRuntime>() {
        runtime.world = None;
        runtime.entities.clear();
    }
    let _ = world;
}

/// Restores authored preview transforms for simulated entities.
pub(crate) fn restore_preview(world: &mut World, scene: &ignit_2d::Scene2D, entities: &[Entity]) {
    let transforms = world.get_component_store_mut::<ignit_ecs_bridge::Transform2D>();
    let Some(transforms) = transforms else {
        return;
    };
    let transforms = transforms.get_mut_store();
    for (shape, entity) in scene.shapes.iter().zip(entities.iter().copied()) {
        if let Some(component) = transforms.get_component_mut(entity.index) {
            *component = ignit_ecs_bridge::Transform2D::from(scene.shape_world_transform(shape));
        }
    }
}

/// Steps the isolated preview simulation for `frame_time` seconds when
/// playing and writes simulated poses into preview transforms.
pub(crate) fn step_preview(world: &mut World, playing: bool, frame_time: f32) {
    #[cfg(feature = "physics2d")]
    {
        if !playing {
            return;
        }
        let poses = {
            let Some(mut runtime) = world.get_resource_mut::<PreviewPhysicsRuntime>() else {
                return;
            };
            let runtime = &mut *runtime;
            let Some(physics) = runtime.world.as_mut() else {
                return;
            };
            let steps = physics.clock_mut().advance(frame_time.max(0.0));
            for _ in 0..steps {
                physics.step();
            }
            runtime
                .entities
                .iter()
                .filter_map(|entity| {
                    physics
                        .pose(*entity)
                        .map(|pose| (*entity, pose.position, pose.rotation))
                })
                .collect::<Vec<_>>()
        };
        if let Some(transforms) = world.get_component_store_mut::<ignit_ecs_bridge::Transform2D>() {
            let transforms = transforms.get_mut_store();
            for (entity, position, rotation) in poses {
                if let Some(component) = transforms.get_component_mut(entity.index) {
                    component.position = cgmath::Vector2::new(position.x, position.y);
                    component.rotation = rotation;
                }
            }
        }
    }
    #[cfg(not(feature = "physics2d"))]
    {
        let _ = (world, playing, frame_time);
    }
}

#[cfg(feature = "physics2d")]
#[derive(Default)]
struct PreviewPhysicsRuntime {
    world: Option<ignit_physics_2d::PhysicsWorld2D>,
    entities: Vec<Entity>,
}
