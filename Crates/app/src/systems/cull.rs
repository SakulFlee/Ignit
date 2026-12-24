//! CPU view-frustum culling and instance compaction.

use std::sync::Arc;

use cgmath::Point3;
use ignit_cull::CullResources;
use ignit_ecs::World;
use ignit_ecs_bridge::{
    ActiveCamera, CameraStore, CullResource, DeviceResource, FrozenFrustum, ModelRealization,
    QueueResource,
};

/// Per-frame CPU frustum-culling system.
///
/// Tests each instance's cached bounding sphere against the camera frustum and
/// compacts visible instance matrices into the persistent cull buffer. Models
/// already own their instance data and bounds, so this no longer re-encodes
/// transforms or allocates per-model byte vectors every frame.
///
/// Call **after** `realize_models()` and **before** extraction.
pub fn sys_frustum_cull(ecs: &mut World) {
    // ── Device / queue ────────────────────────────────────────────────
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

    // ── Frustum (read‑only borrows, scoped) ───────────────────────────
    let frustum = {
        let frozen = ecs
            .get_resource::<FrozenFrustum>()
            .and_then(|f| f.0.clone());
        if let Some(ref data) = frozen {
            data.frustum.clone()
        } else {
            let active = match ecs.get_resource::<ActiveCamera>() {
                Some(a) => a.0,
                None => return,
            };
            let store = match ecs.get_resource::<CameraStore>() {
                Some(s) => s,
                None => return,
            };
            let arc_cam = match store.get(active.index) {
                Some(c) => c,
                None => return,
            };
            let cam = arc_cam.read().unwrap();
            cam.frustum()
        }
    };

    // Instances are drawn front-to-back to reduce G-buffer and forward
    // overdraw. The active camera's position is enough for that ordering; the
    // frozen frustum only affects which instances are visible.
    let camera_position = (|| -> Option<Point3<f32>> {
        let active = ecs.get_resource::<ActiveCamera>()?;
        let store = ecs.get_resource::<CameraStore>()?;
        let camera = store.get(active.0.index)?;
        let camera = camera.read().ok()?;
        Some(camera.position())
    })();

    // ── Snapshot realized models in renderer order ────────────────────
    let models: Vec<Arc<ignit_model::Model>> = {
        let Some(realizations) = ecs.get_component_store::<ModelRealization>() else {
            return;
        };

        realizations
            .dense
            .iter()
            .filter_map(|&entity_id| {
                let index = realizations.sparse.get(entity_id).copied().flatten()?;
                Some(Arc::clone(&realizations.components[index].0))
            })
            .collect()
    };

    if models.is_empty() {
        ecs.insert_resource(CullResource(None));
        return;
    }

    let num_models = models.len() as u32;
    let total_instances: u32 = models.iter().map(|model| model.instance_count()).sum();
    let required_capacity = total_instances.max(1);

    // ── Ensure CullResources exists with sufficient capacity ──────────
    let needs_reallocation = ecs.get_resource::<CullResource>().is_none_or(|resource| {
        resource.0.as_ref().is_none_or(|cull| {
            cull.capacity() < required_capacity || cull.model_capacity() < num_models
        })
    });
    if needs_reallocation {
        ecs.insert_resource(CullResource(Some(CullResources::new(
            &device,
            required_capacity.next_power_of_two(),
            num_models,
        ))));
    }

    // ── CPU frustum cull + upload ─────────────────────────────────────
    let Some(mut guard) = ecs.get_resource_mut::<CullResource>() else {
        return;
    };
    let Some(ref mut cull) = guard.0 else {
        return;
    };

    cull.begin_frame();
    let mut offset = 0u32;

    for model in &models {
        let bounds = model.instance_bounds();
        let instance_data = model.instance_data();
        let previous_instance_data = model.previous_instance_data();
        let instance_count = model.instance_count() as usize;
        let mut visible_indices = Vec::new();

        for (index, bound) in bounds.iter().take(instance_count).enumerate() {
            let center = Point3::new(bound[0], bound[1], bound[2]);
            if frustum.intersects_sphere(&center, bound[3]) {
                visible_indices.push(index);
            }
        }

        if let Some(camera) = camera_position {
            sort_visible_by_distance(&mut visible_indices, bounds, camera);
        }

        let mut visible = 0u32;
        for index in visible_indices {
            let start = index * 64;
            let end = start + 64;
            if end <= instance_data.len() {
                let current = &instance_data[start..end];
                if let Some(previous) = previous_instance_data.get(start..end) {
                    cull.push_instance_pair(current, previous);
                } else {
                    cull.push_instance(current);
                }
                visible += 1;
            }
        }

        cull.push_model(offset, visible);
        offset += visible;
    }

    cull.upload(&queue);
}

/// Orders visible instance indices by distance to the camera, nearest first.
fn sort_visible_by_distance(indices: &mut [usize], bounds: &[[f32; 4]], camera: Point3<f32>) {
    let distance = |index: usize| {
        let Some(bound) = bounds.get(index) else {
            return f32::INFINITY;
        };
        let dx = bound[0] - camera.x;
        let dy = bound[1] - camera.y;
        let dz = bound[2] - camera.z;
        dx * dx + dy * dy + dz * dz
    };

    indices.sort_by(|left, right| {
        distance(*left)
            .partial_cmp(&distance(*right))
            .unwrap_or(std::cmp::Ordering::Equal)
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn visible_instances_are_sorted_nearest_first() {
        let bounds = [
            [10.0, 0.0, 0.0, 1.0],
            [2.0, 0.0, 0.0, 1.0],
            [6.0, 0.0, 0.0, 1.0],
        ];
        let mut indices = vec![0, 1, 2];

        sort_visible_by_distance(&mut indices, &bounds, Point3::new(0.0, 0.0, 0.0));

        assert_eq!(indices, vec![1, 2, 0]);
    }

    #[test]
    fn missing_bounds_sort_last() {
        let bounds = [[4.0, 0.0, 0.0, 1.0]];
        let mut indices = vec![5, 0];

        sort_visible_by_distance(&mut indices, &bounds, Point3::new(0.0, 0.0, 0.0));

        assert_eq!(indices, vec![0, 5]);
    }
}
