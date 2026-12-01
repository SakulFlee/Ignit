//! Shared helpers for the debug panels.

pub mod edit;

use std::any::TypeId;

use ignit_billboard::Text;
use ignit_ecs::{Entity, World};
use ignit_ecs_bridge::{
    ActiveCamera, CameraDescriptor, LightDescriptor, ModelDescriptor, ModelInstances,
};

/// A human-readable label for `entity`, if the engine knows one.
/// A human-readable role/label summary for `entity`, if the engine knows one.
///
/// The ECS row prepends `#{index}:`; this function only returns the role,
/// label and useful details such as `Camera - Default (active)` or
/// `Model - procgeo (1 inst, 15.0k v/30.0k i)`.
pub(crate) fn entity_label(world: &World, entity: &Entity) -> Option<String> {
    let active_camera = world.get_resource::<ActiveCamera>().map(|active| active.0);

    let camera = world
        .component_debug(TypeId::of::<CameraDescriptor>(), entity)
        .and_then(|handle| {
            handle
                .as_any()
                .downcast_ref::<CameraDescriptor>()
                .map(|descriptor| descriptor.label.clone())
        });

    let light = world
        .component_debug(TypeId::of::<LightDescriptor>(), entity)
        .and_then(|handle| {
            handle
                .as_any()
                .downcast_ref::<LightDescriptor>()
                .map(LightDescriptor::kind_label)
        });

    let text = world
        .component_debug(TypeId::of::<Text>(), entity)
        .and_then(|handle| {
            handle
                .as_any()
                .downcast_ref::<Text>()
                .map(|text| text.value.clone())
        });

    let model = world
        .component_debug(TypeId::of::<ModelDescriptor>(), entity)
        .and_then(|handle| {
            handle
                .as_any()
                .downcast_ref::<ModelDescriptor>()
                .map(|descriptor| {
                    let instances = world
                        .component_debug(TypeId::of::<ModelInstances>(), entity)
                        .and_then(|instances| {
                            instances
                                .as_any()
                                .downcast_ref::<ModelInstances>()
                                .map(|instances| instances.0.len())
                        })
                        .unwrap_or(0);

                    (
                        descriptor.label.clone(),
                        instances,
                        descriptor.mesh.vertices.len(),
                        descriptor.mesh.indices.len(),
                    )
                })
        });

    let mut roles = Vec::new();
    let mut label = None;
    let mut details = Vec::new();

    if let Some(camera) = camera {
        roles.push("Camera");
        if !camera.trim().is_empty() {
            label = Some(camera);
        }
        if active_camera == Some(*entity) {
            details.push("active".to_string());
        }
    }

    if let Some(light) = light {
        roles.push("Light");
        if label.is_none() {
            label = Some(light.to_string());
        } else {
            details.push(light.to_string());
        }
    }

    if let Some(text) = text {
        roles.push("Text");
        // The text itself is more useful than the generated "Billboard N"
        // model label, so it replaces the label and the model becomes a detail.
        label = Some(format!("\"{}\"", text_preview(&text)));
    }

    if let Some((model_label, instances, vertices, indices)) = model {
        roles.push("Model");
        if label.is_none() && !model_label.trim().is_empty() {
            label = Some(model_label);
        } else if !model_label.trim().is_empty() {
            details.push(model_label);
        }

        if instances > 0 {
            details.push(format!("{instances} inst"));
        }

        if vertices > 0 || indices > 0 {
            details.push(format!(
                "{}v/{}i",
                format_count(vertices),
                format_count(indices)
            ));
        }
    }

    if roles.is_empty() {
        return None;
    }

    let mut summary = roles.join("/");
    if let Some(label) = label {
        summary.push_str(" - ");
        summary.push_str(&label);
    }
    if !details.is_empty() {
        summary.push_str(" (");
        summary.push_str(&details.join(", "));
        summary.push(')');
    }

    Some(summary)
}

fn text_preview(text: &str) -> String {
    const LIMIT: usize = 48;
    if text.chars().count() <= LIMIT {
        return text.to_string();
    }

    let mut preview = text.chars().take(LIMIT).collect::<String>();
    preview.push('…');
    preview
}

fn format_count(value: usize) -> String {
    if value >= 1_000 {
        format!("{:.1}k", value as f64 / 1_000.0)
    } else {
        value.to_string()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use cgmath::Vector3;
    use ignit_mesh::MeshDescriptor;

    use super::*;

    #[test]
    fn entity_label_includes_the_camera_role_and_label() {
        let mut world = World::new();
        let entity = world.spawn_entity();
        world
            .attach_component(
                &entity,
                CameraDescriptor {
                    label: "Main camera".to_string(),
                    ..CameraDescriptor::default()
                },
            )
            .expect("attachment failed");

        assert_eq!(
            entity_label(&world, &entity).as_deref(),
            Some("Camera - Main camera")
        );
    }

    #[test]
    fn the_active_camera_is_marked() {
        let mut world = World::new();
        let entity = world.spawn_entity();
        world
            .attach_component(&entity, CameraDescriptor::default())
            .expect("attachment failed");
        world.insert_resource(ActiveCamera(entity));

        assert_eq!(
            entity_label(&world, &entity).as_deref(),
            Some("Camera - Default (active)")
        );
    }

    #[test]
    fn lights_show_their_subtype() {
        let mut world = World::new();
        let entity = world.spawn_entity();
        world
            .attach_component(
                &entity,
                LightDescriptor::new_spot(
                    Vector3::new(1.0, 1.0, 1.0),
                    1.0,
                    Vector3::new(0.0, -1.0, 0.0),
                    0.1,
                    0.5,
                ),
            )
            .expect("attachment failed");

        assert_eq!(
            entity_label(&world, &entity).as_deref(),
            Some("Light - Spot")
        );
    }

    #[test]
    fn models_show_their_instance_count() {
        let mut world = World::new();
        let entity = world.spawn_entity();
        world
            .attach_component(
                &entity,
                ModelDescriptor {
                    label: "procgeo".to_string(),
                    mesh: Arc::new(MeshDescriptor::new(Vec::new(), Vec::new())),
                    materials: Vec::new(),
                },
            )
            .expect("descriptor attach failed");
        let mut instances = ModelInstances::new();
        instances.add_identity_instance();
        world
            .attach_component(&entity, instances)
            .expect("instances attach failed");

        assert_eq!(
            entity_label(&world, &entity).as_deref(),
            Some("Model - procgeo (1 inst)")
        );
    }

    #[test]
    fn entity_label_is_none_without_a_recognised_descriptor() {
        let mut world = World::new();
        let entity = world.spawn_entity();

        assert_eq!(entity_label(&world, &entity), None);
    }

    #[test]
    fn large_counts_are_abbreviated() {
        assert_eq!(format_count(999), "999");
        assert_eq!(format_count(1_500), "1.5k");
    }
}
