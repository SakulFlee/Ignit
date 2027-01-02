//! Camera and model realization systems — sync ECS components to GPU state.
//!
//! Uses direct `&mut World` access (not IntoSystem) because these functions
//! need to query multiple component types and attach new components dynamically.

use std::sync::{Arc, RwLock};

use ignit_camera::{Camera, CameraProjection};
use ignit_ecs::World;
use ignit_ecs_bridge::{
    ActiveCamera, CameraDescriptor, CameraDirty, CameraRealization, CameraStore, DeviceResource,
    EnvironmentDescriptorLast, EnvironmentDescriptorResource, EnvironmentGpuResource,
    GlobalTransform, LightBufferResource, LightDescriptor, LightDirty, LightSlotIndex,
    LightSlotTracker, MAX_LIGHTS, MaterialCacheResource, MeshCacheResource, ModelDescriptor,
    ModelDirty, ModelInstances, ModelRealization, PipelineCacheResource, Position, PrevPosition,
    QueueResource, RenderHidden, Rotation, SceneColorFormatResource, ShadowDirtyFlag,
    SkinComponent,
};
use ignit_model::Model;
use ignit_world_environment::WorldEnvironmentDescriptor;
use log::warn;

type ModelRealizeEntry = (
    usize,
    ModelDescriptor,
    ModelInstances,
    Option<GlobalTransform>,
    Option<Arc<ignit_animation::SkinData>>,
    bool,
);

fn camera_projection(desc: &CameraDescriptor) -> CameraProjection {
    match desc.projection_mode {
        ignit_camera::ProjectionMode::Perspective => CameraProjection::Perspective {
            fovy: desc.fovy.0.to_degrees(),
            aspect: desc.aspect,
        },
        ignit_camera::ProjectionMode::Orthographic => CameraProjection::Orthographic {
            height: desc.ortho_height,
            aspect: desc.aspect,
        },
    }
}

/// Scene-color format the renderer was created with.
///
/// Material and skybox pipelines must match it, so read the resource instead
/// of recomputing from live settings.
fn scene_color_format(ecs: &World, features: wgpu::Features) -> wgpu::TextureFormat {
    ecs.get_resource::<SceneColorFormatResource>()
        .map(|resource| resource.0)
        .unwrap_or_else(|| ignit_renderer::preferred_scene_color_format(features))
}

/// Realize (create or update) GPU camera state for all dirty camera entities.
///
/// Call this each frame before building the bind group. It:
/// 1. Iterates entities with CameraDescriptor + Position + Rotation
/// 2. Creates/updates `CameraRealization` for dirty or newly-added cameras
/// 3. Clears dirty flags
pub fn realize_cameras(ecs: &mut World) {
    // Collect device/queue Arcs
    let (device, queue) = {
        let d = match ecs.get_resource::<DeviceResource>() {
            Some(d) => d.0.clone(),
            None => return, // No GPU device yet
        };
        let q = match ecs.get_resource::<QueueResource>() {
            Some(q) => q.0.clone(),
            None => return,
        };
        (d, q)
    };

    // The active camera is driven by the camera controller every frame. Its
    // dirty flag may be absent (manual cameras) or may have been cleared by an
    // earlier realization, so always include it.
    let active_camera = ecs
        .get_resource::<ActiveCamera>()
        .map(|active| active.0.index);

    // Collect entities that need realization
    let entities_to_realize: Vec<(usize, CameraDescriptor, Position, Rotation, bool)> = {
        let descs = ecs.get_component_store::<CameraDescriptor>();
        let positions = ecs.get_component_store::<Position>();
        let rotations = ecs.get_component_store::<Rotation>();

        let (descs, positions, rotations) = match (descs, positions, rotations) {
            (Some(d), Some(p), Some(r)) => (d, p, r),
            _ => return,
        };

        let mut result = Vec::new();
        for &eid in descs.dense.as_slice() {
            let desc_idx = match descs.sparse.get(eid).copied().flatten() {
                Some(i) => i,
                None => continue,
            };
            let pos_idx = match positions.sparse.get(eid).copied().flatten() {
                Some(i) => i,
                None => continue,
            };
            let rot_idx = match rotations.sparse.get(eid).copied().flatten() {
                Some(i) => i,
                None => continue,
            };

            let is_dirty = active_camera == Some(eid)
                || match ecs.get_component_store::<CameraDirty>() {
                    Some(store) => match store.sparse.get(eid).copied().flatten() {
                        Some(idx) => store.components[idx].0,
                        None => true,
                    },
                    None => true, // No dirty flag = needs initial realization
                };

            let has_realization = ecs
                .get_component_store::<CameraRealization>()
                .map(|store| store.sparse.get(eid).copied().flatten().is_some())
                .unwrap_or(false);

            if !is_dirty && has_realization {
                continue;
            }

            result.push((
                eid,
                descs.components[desc_idx].clone(),
                positions.components[pos_idx],
                rotations.components[rot_idx],
                !has_realization, // true = needs new realization
            ));
        }
        result
    };

    // Realize each camera — write to CameraStore and mark entity
    for (eid, desc, pos, rot, needs_new) in entities_to_realize {
        if needs_new {
            // Create new GPU camera
            let gpu_camera = Camera::new_with_projection(
                pos.0,
                rot.0,
                camera_projection(&desc),
                desc.near,
                desc.far,
                desc.global_gamma,
                &device,
                &queue,
            );
            let arc_camera = Arc::new(RwLock::new(gpu_camera));

            // Store in CameraStore
            if let Some(mut store) = ecs.get_resource_mut::<CameraStore>() {
                store.insert(eid, arc_camera);
            }

            // Mark entity as realized
            let generation = ecs.generation(eid);
            let entity = ignit_ecs::Entity::new(eid, generation);
            if let Err(e) = ecs.attach_component(&entity, CameraRealization) {
                warn!(
                    "Failed to attach CameraRealization marker to entity {}: {:?}",
                    eid, e
                );
            }
        } else {
            // Update existing GPU camera via CameraStore
            if let Some(store) = ecs.get_resource::<CameraStore>()
                && let Some(arc_camera) = store.get(eid)
            {
                let mut gpu_camera = arc_camera.write().unwrap();
                gpu_camera.update_from_parts_with_projection(
                    pos.0,
                    rot.0,
                    camera_projection(&desc),
                    desc.near,
                    desc.far,
                    desc.global_gamma,
                    &queue,
                );
            }
        }

        // Clear dirty flag
        if let Some(dirty_store) = ecs.get_component_store_mut::<CameraDirty>()
            && let Some(idx) = dirty_store.sparse.get(eid).copied().flatten()
        {
            dirty_store.get_mut_store().components[idx].0 = false;
        }
    }
}

/// Realize (create or update) GPU model state for all dirty model entities.
///
/// Call this each frame before rendering. It:
/// 1. Iterates entities with ModelDescriptor + ModelInstances + ModelDirty
/// 2. Creates/updates `ModelRealization` for dirty or newly-added models
/// 3. Clears dirty flags
pub fn realize_models(ecs: &mut World) {
    // Collect device/queue/color_format
    let (device, queue, color_format) = {
        let d = match ecs.get_resource::<DeviceResource>() {
            Some(d) => d.0.clone(),
            None => return,
        };
        let q = match ecs.get_resource::<QueueResource>() {
            Some(q) => q.0.clone(),
            None => return,
        };
        let color_format = scene_color_format(ecs, d.features());
        (d, q, color_format)
    };

    // Get cache references (Arc-wrapped RwLocks, cheap to clone)
    let (mesh_cache, material_cache) = {
        let mc = match ecs.get_resource::<MeshCacheResource>() {
            Some(c) => Arc::clone(&c),
            None => return,
        };
        let mtc = match ecs.get_resource::<MaterialCacheResource>() {
            Some(c) => Arc::clone(&c),
            None => return,
        };
        (mc, mtc)
    };

    let pipeline_cache = match ecs.get_resource::<PipelineCacheResource>() {
        Some(cache) => Arc::clone(&cache.0),
        None => return,
    };

    // Collect entities that need realization
    let entities_to_realize: Vec<ModelRealizeEntry> = {
        let descs = match ecs.get_component_store::<ModelDescriptor>() {
            Some(s) => s,
            None => return,
        };
        let instances = match ecs.get_component_store::<ModelInstances>() {
            Some(s) => s,
            None => return,
        };
        let skins = ecs.get_component_store::<SkinComponent>();
        let globals = ecs.get_component_store::<GlobalTransform>();
        let hidden = ecs.get_component_store::<RenderHidden>();

        let mut result = Vec::new();
        for &eid in descs.dense.as_slice() {
            if hidden
                .as_ref()
                .is_some_and(|store| store.get_component(eid).is_some())
            {
                continue;
            }
            let desc_idx = match descs.sparse.get(eid).copied().flatten() {
                Some(i) => i,
                None => continue,
            };
            let inst_idx = match instances.sparse.get(eid).copied().flatten() {
                Some(i) => i,
                None => continue,
            };

            // A missing dirty component means "not dirty" for an already
            // realized model. Treating it as dirty made every model without a
            // flag re-enter the realization path on every frame.
            let is_dirty = ecs
                .get_component_store::<ModelDirty>()
                .and_then(|store| {
                    store
                        .sparse
                        .get(eid)
                        .copied()
                        .flatten()
                        .map(|idx| store.components[idx].0)
                })
                .unwrap_or(false);

            let has_realization = ecs
                .get_component_store::<ModelRealization>()
                .and_then(|store| store.sparse.get(eid).copied().flatten())
                .is_some();

            if !is_dirty && has_realization {
                continue;
            }

            let global = globals.as_ref().and_then(|store| {
                let index = store.sparse.get(eid).copied().flatten()?;
                store.components.get(index).copied()
            });
            result.push((
                eid,
                descs.components[desc_idx].clone(),
                instances.components[inst_idx].clone(),
                global,
                skins.as_ref().and_then(|store| {
                    let index = store.sparse.get(eid).copied().flatten()?;
                    store
                        .components
                        .get(index)
                        .map(|component| Arc::clone(&component.0))
                }),
                !has_realization,
            ));
        }
        result
    };

    // Realize each model
    for (eid, desc, instances, global, skin, needs_new) in entities_to_realize {
        // Hierarchy node transforms compose onto every instance placement.
        let mut transforms = instances.0.clone();
        if let Some(global) = global {
            let node_matrix = global.matrix();
            for transform in transforms.values_mut() {
                *transform =
                    ignit_ecs_bridge::Transform::from_matrix(node_matrix * transform.to_matrix());
            }
        }
        // Build a ModelDescriptor from ECS components
        let model_desc = ignit_model::ModelDescriptor {
            label: desc.label.clone(),
            mesh: desc.mesh.clone(),
            materials: desc.materials.clone(),
            transforms,
            skin,
            skeleton: None,
        };
        // Transform-only changes can update the existing instance buffer in
        // place. Animation will take this path every frame.
        let mut updated_in_place = false;
        if !needs_new
            && let Some(store) = ecs.get_component_store_mut::<ModelRealization>()
            && let Some(index) = store.sparse.get(eid).copied().flatten()
        {
            let realization = &mut store.get_mut_store().components[index].0;
            if realization.source_matches(&model_desc) {
                Arc::make_mut(realization).update_instances(
                    &model_desc.transforms,
                    &device,
                    &queue,
                );
                updated_in_place = true;
            }
        }
        if updated_in_place {
            if let Some(mut dirty_store) = ecs.get_component_store_mut::<ModelDirty>()
                && let Some(index) = dirty_store.sparse.get(eid).copied().flatten()
            {
                dirty_store.components[index].0 = false;
            }
            continue;
        }

        match Model::from_descriptor(
            &model_desc,
            &color_format,
            &device,
            &queue,
            &mesh_cache,
            &material_cache,
            &pipeline_cache,
            Some(&ignit_renderer::GBUFFER_COLOR_FORMATS),
        ) {
            Ok(gpu_model) => {
                if needs_new {
                    let generation = ecs.generation(eid);
                    let entity = ignit_ecs::Entity::new(eid, generation);
                    if let Err(e) =
                        ecs.attach_component(&entity, ModelRealization(Arc::new(gpu_model)))
                    {
                        warn!(
                            "Failed to attach ModelRealization to entity {}: {:?}",
                            eid, e
                        );
                    }
                } else {
                    // Update existing realization by replacing the Arc
                    if let Some(store) = ecs.get_component_store_mut::<ModelRealization>()
                        && let Some(Some(idx)) = store.sparse.get(eid)
                    {
                        store.get_mut_store().components[*idx] =
                            ModelRealization(Arc::new(gpu_model));
                    }
                }
            }
            Err(e) => {
                warn!(
                    "Failed to realize model '{}' (entity {}): {:?}",
                    desc.label, eid, e
                );
            }
        }

        // Clear dirty flag
        if let Some(dirty_store) = ecs.get_component_store_mut::<ModelDirty>()
            && let Some(idx) = dirty_store.sparse.get(eid).copied().flatten()
        {
            dirty_store.get_mut_store().components[idx].0 = false;
        }
    }
}

/// Realize the unified light GPU buffer.
///
/// On first call, pre-allocates a fixed-capacity storage buffer
/// (MAX_LIGHTS × 64 bytes). Each light gets a stable slot index.
/// Dirty lights are written incrementally — only their 64-byte slot
/// is uploaded, not the entire buffer. Lights whose positions have
/// changed are flagged with `ShadowDirtyFlag` for shadow invalidation.
pub fn realize_lights(ecs: &mut World) {
    let (device, queue) = {
        let d = match ecs.get_resource::<DeviceResource>() {
            Some(d) => d.0.clone(),
            None => return,
        };
        let q = match ecs.get_resource::<QueueResource>() {
            Some(q) => q.0.clone(),
            None => return,
        };
        (d, q)
    };

    let max_slots = MAX_LIGHTS as u64;

    // Ensure the pre-allocated buffer exists (created once on first frame)
    {
        let existing = ecs.get_resource::<LightBufferResource>();
        let needs_create = existing.is_none_or(|r| r.0.is_none());
        if needs_create {
            let buf = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("ECS Light Buffer (pre-allocated)"),
                size: max_slots * 64,
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            ecs.insert_resource(LightBufferResource(Some(Arc::new(buf))));
        }
    }

    // Ensure the slot tracker exists
    if ecs.get_resource::<LightSlotTracker>().is_none() {
        ecs.insert_resource(LightSlotTracker::new());
    }

    // Fast preliminary check — is there any work at all?
    // Scans for dirty lights, new lights (lacking LightSlotIndex), moved lights,
    // and removed entities without building full LightDescriptor objects.
    let (has_work, needs_full_pass) = {
        let descs_store = match ecs.get_component_store::<LightDescriptor>() {
            Some(s) => s,
            None => return,
        };
        let slot_store = ecs.get_component_store::<LightSlotIndex>();
        let dirty_store = ecs.get_component_store::<LightDirty>();
        let prev_pos_store = ecs.get_component_store::<PrevPosition>();
        let positions_store = ecs.get_component_store::<Position>();

        let mut found_dirty = false;
        let mut found_new = false;
        let mut found_moved = false;

        for &eid in descs_store.dense.as_slice() {
            // Check if this entity actually has a descriptor
            if descs_store.sparse.get(eid).copied().flatten().is_none() {
                continue;
            }

            // Check dirty flag
            if !found_dirty
                && let Some(ref ds) = dirty_store
                && let Some(d) = ds.get_component(eid)
                && d.is_dirty()
            {
                found_dirty = true;
            }

            // Check if new (no LightSlotIndex yet)
            if !found_new {
                if let Some(ref ss) = slot_store {
                    if ss.get_component(eid).is_none() {
                        found_new = true;
                    }
                } else {
                    // No slot store at all → every light is new
                    found_new = true;
                }
            }

            // Check position changes
            if !found_moved
                && let Some(ref ps) = prev_pos_store
                && let Some(pp) = ps.get_component(eid)
                && let Some(ref pos) = positions_store
                && let Some(ppi) = pos.get_component(eid)
            {
                let diff =
                    (ppi.0.x - pp.0.x).abs() + (ppi.0.y - pp.0.y).abs() + (ppi.0.z - pp.0.z).abs();
                if diff > 1e-6 {
                    found_moved = true;
                }
            }

            if found_dirty && found_new && found_moved {
                break;
            }
        }

        // Check for removed entities (in tracker but not in descriptor store)
        let has_removals = if let Some(tracker) = ecs.get_resource::<LightSlotTracker>() {
            let current: std::collections::HashSet<usize> =
                descs_store.dense.iter().copied().collect();
            tracker
                .entity_to_slot
                .iter()
                .enumerate()
                .any(|(eid, slot)| slot.is_some() && !current.contains(&eid))
        } else {
            false
        };

        (
            found_dirty || found_new || found_moved || has_removals,
            found_new,
        )
    };

    if needs_full_pass {
        ecs.insert_resource(ignit_ecs_bridge::NewLightBootstrap(true));
    }

    if !has_work {
        return;
    }

    // --- Phase 1: Collect full data ---

    let descs_store = match ecs.get_component_store::<LightDescriptor>() {
        Some(s) => s,
        None => return,
    };
    let positions_store = match ecs.get_component_store::<Position>() {
        Some(s) => s,
        None => return,
    };

    let light_entities: Vec<usize> = descs_store.dense.clone();

    struct LightSlotInfo {
        eid: usize,
        slot_idx: u32,
        is_new: bool,
        is_dirty: bool,
        hidden: bool,
        position_moved: bool,
        pos: cgmath::Point3<f32>,
        desc: ignit_light::LightDescriptor,
    }

    let mut slot_infos: Vec<LightSlotInfo> = Vec::new();
    let slot_idx_store = ecs.get_component_store::<LightSlotIndex>();
    let dirty_store = ecs.get_component_store::<LightDirty>();
    let prev_pos_store = ecs.get_component_store::<PrevPosition>();
    let hidden_store = ecs.get_component_store::<RenderHidden>();

    for &eid in &light_entities {
        let desc_idx = match descs_store.sparse.get(eid).copied().flatten() {
            Some(i) => i,
            None => continue,
        };
        let desc_component = &descs_store.components[desc_idx];
        let hidden = hidden_store
            .as_ref()
            .is_some_and(|store| store.get_component(eid).is_some());

        let pos = positions_store
            .sparse
            .get(eid)
            .copied()
            .flatten()
            .map(|pi| positions_store.components[pi].0)
            .unwrap_or(cgmath::Point3::new(0.0, 0.0, 0.0));

        let is_dirty = dirty_store
            .as_ref()
            .and_then(|s| s.get_component(eid))
            .map(|d| d.is_dirty())
            .unwrap_or(false);

        let existing_slot = slot_idx_store
            .as_ref()
            .and_then(|s| s.get_component(eid))
            .map(|si| si.0);

        let prev_pos = prev_pos_store
            .as_ref()
            .and_then(|s| s.get_component(eid))
            .map(|pp| pp.0);

        let position_moved = match prev_pos {
            Some(pp) => {
                (pos.x - pp.x).abs() > 1e-6
                    || (pos.y - pp.y).abs() > 1e-6
                    || (pos.z - pp.z).abs() > 1e-6
            }
            None => false,
        };

        let slot_idx = if let Some(si) = existing_slot {
            si
        } else {
            let tracker = ecs.get_resource_mut::<LightSlotTracker>();
            match tracker {
                Some(mut t) => t.allocate(eid),
                None => 0,
            }
        };

        let light_desc = ignit_light::LightDescriptor {
            label: String::new(),
            light_type: desc_component.light_type.clone(),
            color: desc_component.color,
            position: cgmath::Vector3::new(pos.x, pos.y, pos.z),
            direction: desc_component.direction,
            range: desc_component.range,
        };

        slot_infos.push(LightSlotInfo {
            eid,
            slot_idx,
            is_new: existing_slot.is_none(),
            is_dirty,
            hidden,
            position_moved,
            pos,
            desc: light_desc,
        });
    }

    // Drop all read handles before mutation phase
    drop(slot_idx_store);
    drop(dirty_store);
    drop(prev_pos_store);
    drop(hidden_store);
    drop(positions_store);
    drop(descs_store);

    // --- Phase 2: Mutate state and upload GPU data ---

    let light_buffer = match ecs.get_resource::<LightBufferResource>() {
        Some(r) => match &r.0 {
            Some(buf) => buf.as_ref().clone(),
            None => return,
        },
        None => return,
    };

    // Handle removal: find slots assigned to entities no longer present
    let mut freed_slots: Vec<u32> = Vec::new();
    {
        let current_set: std::collections::HashSet<usize> =
            light_entities.iter().copied().collect();
        let tracker = ecs.get_resource::<LightSlotTracker>();
        if let Some(t) = tracker {
            let zero_buf = vec![0u8; 64];
            for (stale_eid, slot_opt) in t.entity_to_slot.iter().enumerate() {
                if let Some(slot) = slot_opt {
                    let slot = *slot;
                    if !current_set.contains(&stale_eid) && (slot as u64) < max_slots {
                        queue.write_buffer(&light_buffer, slot as u64 * 64, &zero_buf);
                        freed_slots.push(slot);
                    }
                }
            }
        }
    }

    // Free removed slots in the tracker
    if !freed_slots.is_empty()
        && let Some(mut tracker) = ecs.get_resource_mut::<LightSlotTracker>()
    {
        for slot in &freed_slots {
            for entry in tracker.entity_to_slot.iter_mut() {
                if *entry == Some(*slot) {
                    *entry = None;
                }
            }
            tracker.free_slots.push(*slot);
        }
    }

    for info in &slot_infos {
        // Attach LightSlotIndex for new lights
        if info.is_new {
            let light_entity = ignit_ecs::Entity::new(info.eid, ecs.generation(info.eid));
            if ecs
                .attach_component(&light_entity, LightSlotIndex(info.slot_idx))
                .is_err()
            {
                warn!(
                    "realize_lights: failed to attach LightSlotIndex to entity {}",
                    info.eid
                );
            }
            if ecs
                .attach_component(&light_entity, ShadowDirtyFlag(true))
                .is_err()
            {
                warn!(
                    "realize_lights: failed to attach ShadowDirtyFlag to entity {}",
                    info.eid
                );
            }
            if ecs
                .attach_component(&light_entity, PrevPosition(info.pos))
                .is_err()
            {
                warn!(
                    "realize_lights: failed to attach PrevPosition to entity {}",
                    info.eid
                );
            }
        }

        // Upload GPU data for dirty lights. Hidden lights keep their slot but
        // upload a zero record so they cannot light or shadow the scene.
        if info.is_dirty || (info.hidden && info.is_new) {
            let data = if info.hidden {
                [0u8; 64]
            } else {
                info.desc.to_buffer_data()
            };
            if (info.slot_idx as u64) < max_slots {
                queue.write_buffer(&light_buffer, info.slot_idx as u64 * 64, &data);
            }
        }

        // Mark shadow dirty if position moved
        if info.position_moved {
            if let Some(mut store) = ecs.get_component_store_mut::<ShadowDirtyFlag>()
                && let Some(idx) = store.sparse.get(info.eid).copied().flatten()
            {
                store.components[idx].mark_dirty();
            }
            if let Some(mut store) = ecs.get_component_store_mut::<PrevPosition>()
                && let Some(idx) = store.sparse.get(info.eid).copied().flatten()
            {
                store.components[idx] = PrevPosition(info.pos);
            }
        }

        // Light property dirty → shadow also dirty
        if info.is_dirty
            && let Some(mut store) = ecs.get_component_store_mut::<ShadowDirtyFlag>()
            && let Some(idx) = store.sparse.get(info.eid).copied().flatten()
        {
            store.components[idx].mark_dirty();
        }
    }

    // Clear LightDirty flags
    if let Some(mut store) = ecs.get_component_store_mut::<LightDirty>() {
        for &eid in &light_entities {
            if let Some(idx) = store.sparse.get(eid).copied().flatten() {
                store.components[idx].clear();
            }
        }
    }
}

/// Realize the world environment (IBL textures, skybox) from the descriptor.
///
/// If no descriptor has ever been set, automatically generates a default
/// procedural atmospheric-scattering sky.  Use `WorldEnvironmentDescriptor::None`
/// to explicitly opt out of IBL / skybox.
pub fn realize_environment(ecs: &mut World) {
    let (device, queue, color_format) = {
        let d = match ecs.get_resource::<DeviceResource>() {
            Some(d) => d.0.clone(),
            None => return,
        };
        let q = match ecs.get_resource::<QueueResource>() {
            Some(q) => q.0.clone(),
            None => return,
        };
        let color_format = scene_color_format(ecs, d.features());
        (d, q, color_format)
    };

    // If the environment is already realized AND no new descriptor is
    // waiting, there is nothing to do.
    let gpu_env = ecs
        .get_resource::<EnvironmentGpuResource>()
        .and_then(|r| r.0.clone());

    let descriptor_opt = ecs
        .get_resource::<EnvironmentDescriptorResource>()
        .and_then(|r| r.0.clone());
    if gpu_env.is_some() && descriptor_opt.is_none() {
        return;
    }

    // Determine which descriptor to use.
    let descriptor = match descriptor_opt {
        Some(WorldEnvironmentDescriptor::None) => {
            // Explicitly disable the environment (no skybox, no IBL).
            ecs.insert_resource(EnvironmentGpuResource(None));
            ecs.insert_resource(EnvironmentDescriptorResource(None));
            ecs.insert_resource(EnvironmentDescriptorLast(None));
            return;
        }
        Some(d) => d,
        None => {
            // No descriptor was ever set — use a default procedural sky.
            WorldEnvironmentDescriptor::Generated {
                cube_face_size: WorldEnvironmentDescriptor::DEFAULT_SIZE,
                sampling_type: WorldEnvironmentDescriptor::DEFAULT_SAMPLING_TYPE,
                custom_specular_mip_level_count: None,
                parameters: None,
                dynamic: false,
            }
        }
    };

    // Keep a copy for debug controls: the descriptor below is consumed.
    ecs.insert_resource(EnvironmentDescriptorLast(Some(descriptor.clone())));

    // Fast path: a `Generated { dynamic: true }` descriptor that matches the
    // existing environment's size/mips updates the sky **in place** — no
    // texture rebuild, no pipeline recompilation, no `poll_wait`. This keeps
    // per-frame sky animation cheap (see `WorldEnvironment::update_sky_parameters`).
    if let Some(existing) = &gpu_env
        && existing.can_update_dynamic_sky(&descriptor)
    {
        let params = match &descriptor {
            WorldEnvironmentDescriptor::Generated { parameters, .. } => {
                parameters.clone().unwrap_or_default()
            }
            _ => unreachable!("can_update_dynamic_sky only matches Generated"),
        };
        existing.update_sky_parameters(&params, &device, &queue);
        // Descriptor consumed.
        ecs.insert_resource(EnvironmentDescriptorResource(None));
        return;
    }

    match ignit_world_environment::WorldEnvironment::from_descriptor(
        &descriptor,
        Some(color_format),
        &device,
        &queue,
    ) {
        Ok(env) => {
            ecs.insert_resource(EnvironmentGpuResource(Some(Arc::new(env))));
            // Clear the descriptor (consumed)
            ecs.insert_resource(EnvironmentDescriptorResource(None));
        }
        Err(e) => {
            warn!("Failed to realize environment: {:?}", e);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use cgmath::{Vector2, Vector3};
    use ignit_ecs::World;
    use ignit_ecs_bridge::{
        DeviceResource, MaterialCacheResource, MeshCacheResource, ModelDescriptor, ModelDirty,
        ModelInstances, ModelRealization, PipelineCacheResource, QueueResource, RenderHidden,
        SceneColorFormatResource,
    };
    use ignit_material_shader::MaterialShaderDescriptor;
    use ignit_math::Transform;
    use ignit_mesh::{MeshDescriptor, Vertex};

    use super::*;

    fn model_world() -> (World, ignit_ecs::Entity) {
        let (device, queue) = wgpu::Device::noop(&wgpu::DeviceDescriptor::default());
        let mesh = Arc::new(MeshDescriptor::new(
            vec![
                Vertex::new(
                    Vector3::new(0.0, 0.0, 0.0),
                    Vector3::new(0.0, 1.0, 0.0),
                    Vector3::new(1.0, 0.0, 0.0),
                    Vector2::new(0.0, 0.0),
                ),
                Vertex::new(
                    Vector3::new(1.0, 0.0, 0.0),
                    Vector3::new(0.0, 1.0, 0.0),
                    Vector3::new(1.0, 0.0, 0.0),
                    Vector2::new(1.0, 0.0),
                ),
                Vertex::new(
                    Vector3::new(0.0, 1.0, 0.0),
                    Vector3::new(0.0, 1.0, 0.0),
                    Vector3::new(1.0, 0.0, 0.0),
                    Vector2::new(0.0, 1.0),
                ),
            ],
            vec![0, 1, 2],
        ));
        let mut world = World::new();
        world.insert_resource(DeviceResource(Arc::new(device)));
        world.insert_resource(QueueResource(Arc::new(queue)));
        world.insert_resource(MeshCacheResource::default());
        world.insert_resource(MaterialCacheResource::default());
        world.insert_resource(PipelineCacheResource::default());
        world.insert_resource(SceneColorFormatResource(ignit_renderer::SCENE_COLOR_FORMAT));
        let entity = world.spawn_entity();
        world
            .attach_component(
                &entity,
                ModelDescriptor {
                    label: "hidden model".into(),
                    mesh,
                    materials: vec![Arc::new(MaterialShaderDescriptor::default())],
                },
            )
            .unwrap();
        let mut instances = ModelInstances::new();
        instances.add_instance(Transform::identity());
        world.attach_component(&entity, instances).unwrap();
        world.attach_component(&entity, ModelDirty(true)).unwrap();
        (world, entity)
    }

    #[test]
    fn hidden_models_are_not_realized_or_extracted() {
        let (mut world, entity) = model_world();
        world.attach_component(&entity, RenderHidden).unwrap();

        realize_models(&mut world);
        assert!(
            !world
                .get_component_store::<ModelRealization>()
                .is_some_and(|store| store.get_component(entity.index).is_some()),
            "marked models must not be realized while hidden"
        );

        world.detach_component::<RenderHidden>(&entity).unwrap();
        world.attach_component(&entity, ModelDirty(true)).unwrap();
        realize_models(&mut world);
        assert!(
            world
                .get_component_store::<ModelRealization>()
                .is_some_and(|store| store.get_component(entity.index).is_some()),
            "unhiding must realize the model"
        );
        assert_eq!(
            ignit_renderer::RenderScene::from_world(&world).models.len(),
            1
        );

        world.attach_component(&entity, RenderHidden).unwrap();
        assert!(
            ignit_renderer::RenderScene::from_world(&world)
                .models
                .is_empty(),
            "marked models must be absent from render extraction"
        );

        world.detach_component::<RenderHidden>(&entity).unwrap();
        assert_eq!(
            ignit_renderer::RenderScene::from_world(&world).models.len(),
            1
        );
    }
}
