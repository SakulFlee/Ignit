//! Retained 2D scene extraction and the world-2D layer renderer.

use cgmath::Vector2;
use ignit_2d::{Camera2D, Scene2DBatch};
use ignit_ecs::{Commands, ComponentAccess, System, World};
use ignit_ecs_bridge::{
    ActiveCamera2D, Camera2DComponent, DeviceResource, Shape2D, SurfaceFormatResource, Transform2D,
};
use ignit_renderer::{Camera2DUniform, Renderer2D};
use wgpu::{BindGroup, Buffer, BufferDescriptor, BufferUsages};

use crate::module::Module;
use crate::render_layer::RenderLayer;
use crate::render_overlay::{LayerRenderer, RenderOverlayContext};

/// The module that owns the retained 2D scene and its render layer.
pub struct Scene2DModule;

impl Scene2DModule {
    pub fn new() -> Self {
        Self
    }
}

impl Default for Scene2DModule {
    fn default() -> Self {
        Self::new()
    }
}

impl Module for Scene2DModule {
    fn setup(
        &self,
        ecs: &mut World,
        _device: &wgpu::Device,
        _queue: &wgpu::Queue,
    ) -> Vec<Box<dyn System>> {
        if ecs.get_resource::<Scene2DBatch>().is_none() {
            ecs.insert_resource(Scene2DBatch::default());
        }

        vec![Box::new(Extract2DSystem::new())]
    }

    fn register_overlays(
        &self,
        ecs: &mut World,
        layer_renderers: &mut Vec<Box<dyn LayerRenderer>>,
    ) {
        let format = ecs
            .get_resource::<SurfaceFormatResource>()
            .map(|format| format.0)
            .unwrap_or(wgpu::TextureFormat::Bgra8UnormSrgb);

        let Some(device) = ecs.get_resource::<DeviceResource>() else {
            ignit_core::logging::warn!(
                "Scene2DModule: no DeviceResource, skipping 2D layer registration"
            );
            return;
        };

        layer_renderers.push(Box::new(World2DLayer::new(&device.0, format)));
    }
}

/// Extracts visible [`Shape2D`] entities into [`Scene2DBatch`].
///
/// Shapes are sorted by their `z` value, then by entity index for deterministic
/// ordering when two shapes share a depth.
pub struct Extract2DSystem {
    access: ComponentAccess,
}

impl Extract2DSystem {
    pub fn new() -> Self {
        Self {
            access: ComponentAccess::new()
                .reads::<Shape2D>()
                .reads::<Transform2D>()
                .writes::<Scene2DBatch>(),
        }
    }
}

impl Default for Extract2DSystem {
    fn default() -> Self {
        Self::new()
    }
}

impl System for Extract2DSystem {
    fn name(&self) -> &str {
        "sys_extract_2d"
    }

    fn access(&self) -> &ComponentAccess {
        &self.access
    }

    fn run(&mut self, world: &World, _commands: &mut Commands) {
        let Some(mut output) = world.get_resource_mut::<Scene2DBatch>() else {
            return;
        };
        output.clear();

        let Some(shapes) = world.get_component_store::<Shape2D>() else {
            return;
        };
        let Some(transforms) = world.get_component_store::<Transform2D>() else {
            return;
        };

        let mut ordered = Vec::with_capacity(shapes.dense.len());
        for &entity_index in &shapes.dense {
            let Some(shape_index) = shapes.sparse.get(entity_index).copied().flatten() else {
                continue;
            };
            let shape = &shapes.components[shape_index];
            if !shape.visible {
                continue;
            }
            if transforms
                .sparse
                .get(entity_index)
                .copied()
                .flatten()
                .is_none()
            {
                continue;
            }

            ordered.push((shape.z, entity_index));
        }

        ordered.sort_by(|(z_a, entity_a), (z_b, entity_b)| {
            z_a.total_cmp(z_b).then_with(|| entity_a.cmp(entity_b))
        });

        for (_, entity_index) in ordered {
            let Some(shape_index) = shapes.sparse.get(entity_index).copied().flatten() else {
                continue;
            };
            let Some(transform_index) = transforms.sparse.get(entity_index).copied().flatten()
            else {
                continue;
            };

            let shape = &shapes.components[shape_index];
            let transform = &transforms.components[transform_index];
            let mut vertices = shape.vertices();
            for vertex in &mut vertices {
                let world_position =
                    transform.transform_point(Vector2::new(vertex.position[0], vertex.position[1]));
                vertex.position = [world_position.x, world_position.y];
            }

            output.batch.push_shape(&vertices);
            output.stats.shapes += 1;
        }

        output.stats.vertices = output.batch.vertex_count();
        output.stats.draw_calls = output.batch.draw_call_count();
    }
}

struct World2DLayer {
    renderer: Renderer2D,
    camera_buffer: Buffer,
    camera_bind_group: BindGroup,
}

impl World2DLayer {
    fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        let renderer = Renderer2D::new(device, format);
        let camera_buffer = device.create_buffer(&BufferDescriptor {
            label: Some("2D Camera Buffer"),
            size: std::mem::size_of::<Camera2DUniform>() as u64,
            usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let camera_bind_group = renderer.create_bind_group(device, &camera_buffer);

        Self {
            renderer,
            camera_buffer,
            camera_bind_group,
        }
    }
}

impl LayerRenderer for World2DLayer {
    fn layer(&self) -> RenderLayer {
        RenderLayer::World2D
    }

    fn debug_name(&self) -> &str {
        "ignit-world-2d"
    }

    fn render(&mut self, ctx: RenderOverlayContext) {
        let Some(scene) = ctx.ecs.get_resource::<Scene2DBatch>() else {
            return;
        };
        if scene.is_empty() {
            return;
        }

        let camera = active_camera(ctx.ecs);
        let view_projection =
            camera.build_view_projection_matrix(ctx.screen_size.0, ctx.screen_size.1);
        let view_projection: [[f32; 4]; 4] = view_projection.into();
        let uniform = Camera2DUniform {
            view_proj: view_projection,
            screen_size: [ctx.screen_size.0, ctx.screen_size.1],
            _padding: [0.0; 2],
        };
        ctx.queue
            .write_buffer(&self.camera_buffer, 0, bytemuck::bytes_of(&uniform));

        let Some(encoder) = ctx.encoder else {
            return;
        };

        self.renderer
            .upload(ctx.device, ctx.queue, &scene.batch.vertices);

        let mut render_pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("2D Scene Pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: ctx.target_view,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
                depth_slice: None,
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });

        render_pass.set_pipeline(self.renderer.pipeline());
        render_pass.set_bind_group(0, &self.camera_bind_group, &[]);
        render_pass.set_vertex_buffer(0, self.renderer.vertex_buffer().slice(..));
        render_pass.draw(0..scene.batch.vertex_count() as u32, 0..1);
    }
}

fn active_camera(ecs: &World) -> Camera2D {
    let Some(active) = ecs.get_resource::<ActiveCamera2D>() else {
        return Camera2D::default();
    };

    ecs.get_component_store::<Camera2DComponent>()
        .and_then(|store| store.get_component(active.0.index).cloned())
        .map(|camera| camera.0)
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use cgmath::Vector2;

    fn run_extract(world: &World) -> Scene2DBatch {
        let mut system = Extract2DSystem::new();
        let mut commands = Commands::new();
        system.run(world, &mut commands);
        world
            .get_resource::<Scene2DBatch>()
            .map(|batch| batch.clone())
            .unwrap()
    }

    #[test]
    fn extracts_visible_shapes_with_transforms() {
        let mut world = World::new();
        world.insert_resource(Scene2DBatch::default());

        let _visible = world.spawn_bundle((
            Transform2D::from_translation(Vector2::new(1.0, 2.0)),
            Shape2D::quad(Vector2::new(2.0, 2.0), [1.0, 0.0, 0.0, 1.0]),
        ));
        let _hidden = world.spawn_bundle((
            Transform2D::identity(),
            Shape2D::quad(Vector2::new(1.0, 1.0), [0.0, 1.0, 0.0, 1.0]).hidden(),
        ));

        let output = run_extract(&world);
        assert_eq!(output.stats.shapes, 1);
        assert_eq!(output.stats.vertices, 6);
        assert!(output.batch.vertices.iter().all(|vertex| {
            vertex.position[0] >= 0.0
                && vertex.position[0] <= 2.0
                && vertex.position[1] >= 1.0
                && vertex.position[1] <= 3.0
        }));
    }

    #[test]
    fn pivot_offsets_local_geometry() {
        let shape =
            Shape2D::quad(Vector2::new(2.0, 2.0), [1.0; 4]).with_pivot(Vector2::new(0.0, 0.0));
        let vertices = shape.vertices();

        let min_x = vertices
            .iter()
            .map(|vertex| vertex.position[0])
            .fold(f32::INFINITY, f32::min);
        let min_y = vertices
            .iter()
            .map(|vertex| vertex.position[1])
            .fold(f32::INFINITY, f32::min);
        let max_x = vertices
            .iter()
            .map(|vertex| vertex.position[0])
            .fold(f32::NEG_INFINITY, f32::max);
        let max_y = vertices
            .iter()
            .map(|vertex| vertex.position[1])
            .fold(f32::NEG_INFINITY, f32::max);

        assert!((min_x - 0.0).abs() < 1e-5);
        assert!((min_y - 0.0).abs() < 1e-5);
        assert!((max_x - 2.0).abs() < 1e-5);
        assert!((max_y - 2.0).abs() < 1e-5);
    }

    #[test]
    fn z_order_is_deterministic() {
        let mut world = World::new();
        world.insert_resource(Scene2DBatch::default());

        world.spawn_bundle((
            Transform2D::identity(),
            Shape2D::quad(Vector2::new(1.0, 1.0), [1.0, 0.0, 0.0, 1.0]).with_z(10.0),
        ));
        world.spawn_bundle((
            Transform2D::identity(),
            Shape2D::quad(Vector2::new(1.0, 1.0), [0.0, 1.0, 0.0, 1.0]).with_z(-1.0),
        ));

        let output = run_extract(&world);
        assert_eq!(output.stats.vertices, 12);
        // The z=-1 shape must be extracted first.
        assert_eq!(output.batch.vertices[0].color, [0.0, 1.0, 0.0, 1.0]);
    }
}
