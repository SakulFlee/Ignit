//! Transform hierarchy, slot, and attachment debug lines.
//!
//! [`TransformDebug`] installs a passive module that publishes world-space
//! line vertices for parent/child links, named slots, and runtime attachments
//! into [`TransformDebugLineSegments`]. The main debug overlay appends those
//! lines alongside its own and the physics/audio overlays. All categories are
//! off by default and are toggled from the quick settings menu or the debug
//! UI.

use cgmath::{InnerSpace, Matrix4, Vector3};
use ignit_app::Module;
use ignit_ecs::hierarchy::Parent;
use ignit_ecs::{Commands, ComponentAccess, System, World};
use ignit_ecs_bridge::{
    Attachment, GlobalTransform, LocalTransform, Position, Rotation, SkeletonComponent, Slots,
    slot_world_transform, world_global_transform,
};
use wgpu::{Device, Queue};

const MAX_LINES: usize = 2048;
const HIERARCHY_COLOR: [f32; 3] = [0.3, 0.8, 1.0];
const SLOT_COLOR: [f32; 3] = [0.3, 1.0, 0.5];
const ATTACHMENT_COLOR: [f32; 3] = [1.0, 0.55, 0.2];
const AXIS_X_COLOR: [f32; 3] = [1.0, 0.3, 0.3];
const AXIS_Y_COLOR: [f32; 3] = [0.35, 1.0, 0.35];
const AXIS_Z_COLOR: [f32; 3] = [0.35, 0.55, 1.0];

/// Which transform hierarchy categories the debug overlay draws.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TransformDebugSettings {
    /// Master switch. Toggle it from the quick settings menu or the debug UI.
    pub enabled: bool,
    /// Draw parent/child link lines and node axes.
    pub hierarchy: bool,
    /// Draw named slots and their axes.
    pub slots: bool,
    /// Draw attachment link lines from slot to follower.
    pub attachments: bool,
    /// Axis length in metres.
    pub axis_length: f32,
}

impl Default for TransformDebugSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            hierarchy: true,
            slots: true,
            attachments: true,
            axis_length: 0.35,
        }
    }
}

/// World-space line vertices published by the transform debug overlay.
///
/// Kept separate from [`DebugLineSegments`](crate::DebugLineSegments) and
/// [`AudioDebugLineSegments`](crate::AudioDebugLineSegments) so every producer
/// can clear its own buffer independently.
#[derive(Debug, Clone, Default)]
pub struct TransformDebugLineSegments(pub Vec<[f32; 6]>);

/// Draws transform hierarchy, slot, and attachment links on the debug overlay.
#[derive(Debug, Clone, Default)]
pub struct TransformDebug;

impl TransformDebug {
    /// Creates the module with the overlay disabled by default.
    pub fn new() -> Self {
        Self
    }
}

impl Module for TransformDebug {
    fn setup(&self, ecs: &mut World, _device: &Device, _queue: &Queue) -> Vec<Box<dyn System>> {
        if ecs.get_resource::<TransformDebugSettings>().is_none() {
            ecs.insert_resource(TransformDebugSettings::default());
        }
        if ecs.get_resource::<TransformDebugLineSegments>().is_none() {
            ecs.insert_resource(TransformDebugLineSegments::default());
        }

        vec![Box::new(TransformDebugSystem::new())]
    }
}

struct TransformDebugSystem {
    access: ComponentAccess,
}

impl TransformDebugSystem {
    fn new() -> Self {
        Self {
            access: ComponentAccess::new()
                .reads::<TransformDebugSettings>()
                .reads::<GlobalTransform>()
                .reads::<LocalTransform>()
                .reads::<Position>()
                .reads::<Rotation>()
                .reads::<Parent>()
                .reads::<Slots>()
                .reads::<Attachment>()
                .reads::<SkeletonComponent>()
                .writes::<TransformDebugLineSegments>(),
        }
    }
}

impl System for TransformDebugSystem {
    fn name(&self) -> &str {
        "sys_transform_debug"
    }

    fn access(&self) -> &ComponentAccess {
        &self.access
    }

    fn run(&mut self, world: &World, _commands: &mut Commands) {
        let Some(settings) = world
            .get_resource::<TransformDebugSettings>()
            .map(|settings| *settings)
        else {
            return;
        };
        let Some(mut lines) = world.get_resource_mut::<TransformDebugLineSegments>() else {
            return;
        };
        lines.0.clear();
        if !settings.enabled {
            return;
        }

        let hierarchy_links: Vec<(ignit_ecs::Entity, ignit_ecs::Entity)> = if settings.hierarchy {
            let Some(parents) = world.get_component_store::<Parent>() else {
                return;
            };
            world
                .entities()
                .filter_map(|entity| {
                    let parent = parents.get_component(entity.index)?;
                    world.is_valid(&parent.0).then_some((entity, parent.0))
                })
                .collect()
        } else {
            Vec::new()
        };
        let node_globals: Vec<Matrix4<f32>> = if settings.hierarchy {
            let Some(globals) = world.get_component_store::<GlobalTransform>() else {
                return;
            };
            globals
                .dense
                .iter()
                .filter_map(|&entity| globals.get_component(entity).map(|global| global.matrix()))
                .collect()
        } else {
            Vec::new()
        };
        let slot_targets: Vec<(ignit_ecs::Entity, Vec<String>)> = if settings.slots {
            let Some(slots_store) = world.get_component_store::<Slots>() else {
                return;
            };
            world
                .entities()
                .filter_map(|entity| {
                    let slots = slots_store.get_component(entity.index)?;
                    (!slots.is_empty())
                        .then(|| (entity, slots.0.keys().cloned().collect::<Vec<_>>()))
                })
                .collect()
        } else {
            Vec::new()
        };
        let attachment_targets: Vec<(ignit_ecs::Entity, ignit_ecs::Entity, String)> =
            if settings.attachments {
                let Some(attachments) = world.get_component_store::<Attachment>() else {
                    return;
                };
                world
                    .entities()
                    .filter_map(|entity| {
                        let attachment = attachments.get_component(entity.index)?;
                        Some((entity, attachment.target, attachment.slot.clone()))
                    })
                    .collect()
            } else {
                Vec::new()
            };

        for (child, parent) in hierarchy_links {
            let parent_world = world_global_transform(world, &parent);
            let child_world = world_global_transform(world, &child);
            push_line(
                &mut lines.0,
                parent_world.position(),
                child_world.position(),
                HIERARCHY_COLOR,
            );
        }
        for matrix in node_globals {
            push_axes(&mut lines.0, matrix, settings.axis_length);
        }
        for (entity, names) in slot_targets {
            let host_world = world_global_transform(world, &entity);
            for name in names {
                let Some(slot_world) = slot_world_transform(world, &entity, &name) else {
                    continue;
                };
                push_line(
                    &mut lines.0,
                    host_world.position(),
                    slot_world.position(),
                    SLOT_COLOR,
                );
                push_axes(
                    &mut lines.0,
                    slot_world.matrix(),
                    settings.axis_length * 0.75,
                );
            }
        }
        for (follower, target, slot) in attachment_targets {
            let Some(slot_world) = slot_world_transform(world, &target, &slot) else {
                continue;
            };
            let follower_world = world_global_transform(world, &follower);
            push_line(
                &mut lines.0,
                slot_world.position(),
                follower_world.position(),
                ATTACHMENT_COLOR,
            );
            push_axes(
                &mut lines.0,
                follower_world.matrix(),
                settings.axis_length * 0.75,
            );
        }
    }
}

fn push_line(
    lines: &mut Vec<[f32; 6]>,
    from: cgmath::Point3<f32>,
    to: cgmath::Point3<f32>,
    color: [f32; 3],
) {
    if lines.len() + 2 > MAX_LINES * 2 {
        return;
    }
    lines.push([from.x, from.y, from.z, color[0], color[1], color[2]]);
    lines.push([to.x, to.y, to.z, color[0], color[1], color[2]]);
}

fn push_axes(lines: &mut Vec<[f32; 6]>, matrix: Matrix4<f32>, length: f32) {
    let origin = matrix.w;
    let origin = cgmath::Point3::new(origin.x, origin.y, origin.z);
    for (axis, color) in [
        (
            Vector3::new(matrix.x.x, matrix.x.y, matrix.x.z),
            AXIS_X_COLOR,
        ),
        (
            Vector3::new(matrix.y.x, matrix.y.y, matrix.y.z),
            AXIS_Y_COLOR,
        ),
        (
            Vector3::new(matrix.z.x, matrix.z.y, matrix.z.z),
            AXIS_Z_COLOR,
        ),
    ] {
        let magnitude = axis.magnitude();
        if magnitude <= f32::EPSILON || !magnitude.is_finite() {
            continue;
        }
        let direction = axis / magnitude;
        push_line(lines, origin, origin + direction * length, color);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ignit_ecs::hierarchy::add_child;
    use ignit_ecs_bridge::{
        LocalTransform, Slot, Slots, Transform, TransformInheritance, attach_to_slot,
        propagate_transforms,
    };

    fn translation(x: f32, y: f32, z: f32) -> Transform {
        Transform::new(
            Vector3::new(x, y, z),
            cgmath::Quaternion::new(1.0, 0.0, 0.0, 0.0),
            Vector3::new(1.0, 1.0, 1.0),
        )
    }

    fn run(world: &mut World, settings: TransformDebugSettings) -> Vec<[f32; 6]> {
        world.insert_resource(settings);
        let mut system = TransformDebugSystem::new();
        let mut commands = Commands::new();
        system.run(world, &mut commands);
        world
            .get_resource::<TransformDebugLineSegments>()
            .unwrap()
            .0
            .clone()
    }

    #[test]
    fn draws_each_transform_category() {
        let mut world = World::new();
        let mut slots = Slots::new();
        slots.insert("hand", Slot::host(translation(0.5, 0.0, 0.0)));
        let carrier = world.spawn_bundle((LocalTransform(translation(10.0, 0.0, 0.0)), slots));
        let child = world.spawn_entity();
        world
            .attach_component(&child, LocalTransform(translation(1.0, 0.0, 0.0)))
            .unwrap();
        add_child(&mut world, &carrier, &child).unwrap();
        let follower = world.spawn_entity();
        attach_to_slot(
            &mut world,
            &follower,
            &carrier,
            "hand",
            Transform::identity(),
            TransformInheritance::FULL,
        )
        .unwrap();
        propagate_transforms(&mut world);
        world.insert_resource(TransformDebugLineSegments::default());

        let all = run(
            &mut world,
            TransformDebugSettings {
                enabled: true,
                ..Default::default()
            },
        );
        assert!(!all.is_empty());
        assert!(all.len() <= MAX_LINES * 2);
        assert_eq!(all.len() % 2, 0);

        let hierarchy_only = run(
            &mut world,
            TransformDebugSettings {
                enabled: true,
                hierarchy: true,
                slots: false,
                attachments: false,
                ..Default::default()
            },
        );
        let slots_only = run(
            &mut world,
            TransformDebugSettings {
                enabled: true,
                hierarchy: false,
                slots: true,
                attachments: false,
                ..Default::default()
            },
        );
        let attachments_only = run(
            &mut world,
            TransformDebugSettings {
                enabled: true,
                hierarchy: false,
                slots: false,
                attachments: true,
                ..Default::default()
            },
        );
        assert!(!hierarchy_only.is_empty());
        assert!(!slots_only.is_empty());
        assert!(!attachments_only.is_empty());
        assert!(hierarchy_only.len() + slots_only.len() + attachments_only.len() == all.len());

        let disabled = run(
            &mut world,
            TransformDebugSettings {
                enabled: false,
                ..Default::default()
            },
        );
        assert!(disabled.is_empty());
    }
}
