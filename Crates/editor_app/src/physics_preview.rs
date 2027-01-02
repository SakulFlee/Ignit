//! Optional isolated 2D and 3D physics simulation preview for the scene editor.
//!
//! The preview owns a private `PhysicsWorld2D` or `PhysicsWorld3D` and never
//! inserts rigid-body components into the host ECS. Simulation poses are
//! written only to the editor's preview transforms (or preview model
//! instances), so authored scene data and host gameplay physics stay
//! untouched.

use ignit_ecs::{Entity, World};

/// Whether live 2D physics preview is compiled into this build.
pub(crate) const fn available() -> bool {
    cfg!(feature = "physics2d")
}

/// Whether live 3D physics preview is compiled into this build.
pub(crate) const fn available_3d() -> bool {
    cfg!(feature = "physics3d")
}

/// Counts live ECS rigid bodies that the host 3D physics system can simulate.
pub(crate) fn host_body_count_3d(world: &World) -> usize {
    #[cfg(feature = "physics3d")]
    {
        world
            .get_component_store::<ignit_physics_3d::RigidBody3D>()
            .map_or(0, |store| store.components.len())
    }
    #[cfg(not(feature = "physics3d"))]
    {
        let _ = world;
        0
    }
}

/// Pauses or resumes the host's automatic 3D physics stepping.
///
/// Only installs or updates [`PhysicsPaused3D`] when the host actually has a
/// [`PhysicsWorld3D`], so editor-only apps without a 3D physics module are
/// untouched.
pub(crate) fn set_host_paused_3d(world: &mut World, paused: bool) {
    #[cfg(feature = "physics3d")]
    {
        use ignit_physics_3d::{PhysicsPaused3D, PhysicsWorld3D};

        if world.get_resource::<PhysicsWorld3D>().is_none() {
            return;
        }
        let current = world.get_resource::<PhysicsPaused3D>().map(|state| state.0);
        if paused {
            if current != Some(true) {
                world.insert_resource(PhysicsPaused3D(true));
            }
        } else if current == Some(true) {
            world.insert_resource(PhysicsPaused3D(false));
        }
    }
    #[cfg(not(feature = "physics3d"))]
    {
        let _ = (world, paused);
    }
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

/// Builds the isolated 3D preview world from the active scene's declarations.
///
/// Returns the number of bodies that were attached to preview entities.
pub(crate) fn reset_preview_3d(
    world: &mut World,
    viewport: &ignit_scene_editor::SceneViewport,
    scene: &ignit_procgeo::scene::SceneBuilder,
    playing: bool,
) -> usize {
    #[cfg(feature = "physics3d")]
    {
        use ignit_physics::{CollisionLayers, FixedStep, PhysicsPose3D};
        use ignit_physics_3d::{Collider3D, ColliderShape3D, PhysicsWorld3D, RigidBody3D};
        use ignit_procgeo::scene::{SceneCollider, SceneMotion, ScenePhysics, SceneShape};

        fn shape_half_extents(shape: &SceneShape) -> [f32; 3] {
            match shape {
                SceneShape::Plane { size, .. } => [size[0] * 0.5, 0.04, size[1] * 0.5],
                SceneShape::Box { size } => [size[0] * 0.5, size[1] * 0.5, size[2] * 0.5],
                SceneShape::UvSphere { radius, .. }
                | SceneShape::Icosphere { radius, .. }
                | SceneShape::Disk { radius, .. } => [*radius, *radius, *radius],
                SceneShape::Cylinder { radius, height, .. }
                | SceneShape::Cone { radius, height, .. } => [*radius, *height * 0.5, *radius],
                SceneShape::Torus {
                    major_radius,
                    minor_radius,
                    ..
                } => [
                    *major_radius + *minor_radius,
                    *minor_radius,
                    *major_radius + *minor_radius,
                ],
                SceneShape::Capsule { radius, height, .. } => {
                    [*radius, *height * 0.5 + *radius, *radius]
                }
                SceneShape::Terrain {
                    width,
                    depth,
                    height,
                    ..
                } => [*width * 0.5, *height * 0.5, *depth * 0.5],
                SceneShape::Grid { width, depth, .. } => [*width * 0.5, 0.04, *depth * 0.5],
            }
        }

        fn collider_from_scene(physics: &ScenePhysics, shape: &SceneShape) -> Collider3D {
            let shape = match physics.collider {
                SceneCollider::Auto => {
                    let half = shape_half_extents(shape);
                    ColliderShape3D::cuboid(cgmath::Vector3::new(half[0], half[1], half[2]))
                }
                SceneCollider::Cuboid { half_extents } => ColliderShape3D::cuboid(
                    cgmath::Vector3::new(half_extents[0], half_extents[1], half_extents[2]),
                ),
                SceneCollider::Ball { radius } => ColliderShape3D::ball(radius),
                SceneCollider::Capsule {
                    half_height,
                    radius,
                } => ColliderShape3D::capsule(half_height, radius),
            };
            let mut collider = Collider3D::new(shape);
            collider.sensor = physics.sensor;
            collider.friction = physics.friction;
            collider.restitution = physics.restitution;
            collider.density = physics.density;
            collider.contact_force_threshold = physics.contact_force_threshold;
            collider.layers =
                CollisionLayers::new(physics.collision_memberships, physics.collision_filters);
            collider
        }

        let mut physics = PhysicsWorld3D::new();
        *physics.clock_mut() = FixedStep::new(60.0);
        let mut simulated = Vec::new();
        for entity in &scene.entities {
            let Some(decl) = &entity.physics else {
                continue;
            };
            let Some(id) = entity.id.as_deref() else {
                continue;
            };
            let Some(preview_entity) = viewport.preview_model_entity(id) else {
                continue;
            };
            let world_transform = scene
                .world_transform(id)
                .unwrap_or_else(|| entity.transform.clone());
            let pose = PhysicsPose3D::new(
                cgmath::Point3::new(
                    world_transform.position[0],
                    world_transform.position[1],
                    world_transform.position[2],
                ),
                cgmath::Quaternion::new(
                    world_transform.rotation[0],
                    world_transform.rotation[1],
                    world_transform.rotation[2],
                    world_transform.rotation[3],
                ),
            );
            let body = match decl.motion {
                SceneMotion::Static => RigidBody3D::fixed(),
                SceneMotion::Dynamic => RigidBody3D::dynamic(),
                SceneMotion::Kinematic => RigidBody3D::kinematic(),
            }
            .with_gravity_scale(decl.gravity_scale)
            .with_damping(decl.linear_damping, decl.angular_damping);
            if physics.insert_body(preview_entity, &body, pose).is_none() {
                continue;
            }
            if !physics.attach_collider(preview_entity, &collider_from_scene(decl, &entity.shape)) {
                physics.remove_body(preview_entity);
                continue;
            }
            simulated.push(PreviewBody3D {
                id: id.to_string(),
                entity: preview_entity,
                scale: world_transform.scale,
            });
        }
        let _ = playing;
        let count = simulated.len();
        if let Some(mut runtime) = world.get_resource_mut::<PreviewPhysicsRuntime3D>() {
            runtime.world = Some(physics);
            runtime.bodies = simulated;
        } else {
            world.insert_resource(PreviewPhysicsRuntime3D {
                world: Some(physics),
                bodies: simulated,
            });
        }
        count
    }
    #[cfg(not(feature = "physics3d"))]
    {
        let _ = (world, viewport, scene, playing);
        0
    }
}

/// Clears the isolated 3D preview simulation.
pub(crate) fn clear_preview_3d(world: &mut World) {
    #[cfg(feature = "physics3d")]
    if let Some(mut runtime) = world.get_resource_mut::<PreviewPhysicsRuntime3D>() {
        runtime.world = None;
        runtime.bodies.clear();
    }
    let _ = world;
}

/// Steps the isolated 3D preview simulation when playing and writes simulated
/// poses into preview model instances.
pub(crate) fn step_preview_3d(
    world: &mut World,
    viewport: &mut ignit_scene_editor::SceneViewport,
    playing: bool,
    frame_time: f32,
) {
    #[cfg(feature = "physics3d")]
    {
        if !playing {
            return;
        }
        let poses = {
            let Some(mut runtime) = world.get_resource_mut::<PreviewPhysicsRuntime3D>() else {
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
                .bodies
                .iter()
                .filter_map(|body| {
                    physics.pose(body.entity).map(|pose| {
                        (
                            body.id.clone(),
                            ignit_procgeo::scene::TransformDef {
                                position: [pose.position.x, pose.position.y, pose.position.z],
                                rotation: [
                                    pose.rotation.s,
                                    pose.rotation.v.x,
                                    pose.rotation.v.y,
                                    pose.rotation.v.z,
                                ],
                                scale: body.scale,
                            },
                        )
                    })
                })
                .collect::<Vec<_>>()
        };
        for (id, transform) in poses {
            let _ = viewport.set_preview_model_transform(world, &id, transform.clone(), transform);
        }
    }
    #[cfg(not(feature = "physics3d"))]
    {
        let _ = (world, viewport, playing, frame_time);
    }
}

#[cfg(feature = "physics3d")]
struct PreviewBody3D {
    id: String,
    entity: Entity,
    scale: [f32; 3],
}

#[cfg(feature = "physics3d")]
#[derive(Default)]
struct PreviewPhysicsRuntime3D {
    world: Option<ignit_physics_3d::PhysicsWorld3D>,
    bodies: Vec<PreviewBody3D>,
}
