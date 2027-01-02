//! Retained 2D scene extraction and the world-2D layer renderer.

use cgmath::{Point2, Vector2};
use ignit_2d::{Camera2D, ClipRect, Scene2DBatch, Scene2DViewport};
use ignit_ecs::{Commands, ComponentAccess, System, World};
use ignit_ecs_bridge::{
    ActiveCamera2D, Camera2DComponent, CursorPosition, CursorWorld2D, DeviceResource, InputCapture,
    Shape2D, SurfaceFormatResource, Transform2D, WindowSize,
};
use ignit_renderer::{Camera2DUniform, Renderer2D};
use wgpu::{BindGroup, Buffer, BufferDescriptor, BufferUsages};

use crate::module::Module;
use crate::render_layer::RenderLayer;
use crate::render_overlay::{LayerRenderer, RenderOverlayContext};

/// The module that owns the retained 2D scene and its render layer.
pub struct Scene2DModule;

impl Scene2DModule {
    /// Creates the 2D scene module.
    ///
    /// # Example
    ///
    /// ```
    /// use ignit_app::Scene2DModule;
    ///
    /// let _module = Scene2DModule::new();
    /// ```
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
        if ecs.get_resource::<CursorWorld2D>().is_none() {
            ecs.insert_resource(CursorWorld2D::default());
        }

        vec![
            Box::new(Extract2DSystem::new()),
            Box::new(UpdateCursorWorld2DSystem::new()),
        ]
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
    /// Creates the 2D scene extraction system.
    ///
    /// # Example
    ///
    /// ```
    /// use ignit_app::Extract2DSystem;
    /// use ignit_ecs::System;
    ///
    /// let system = Extract2DSystem::new();
    /// assert_eq!(system.name(), "sys_extract_2d");
    /// ```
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

        // Cull against the camera's visible world rectangle. Without a window
        // size (for example in a headless test) nothing is culled.
        let visible = world.get_resource::<WindowSize>().map(|window| {
            ClipRect::from_camera(&active_camera(world), window.0.x as f32, window.0.y as f32)
        });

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

            let bounds = world_bounds(shape, transform);
            if let Some(visible) = &visible
                && !visible.intersects(&bounds)
            {
                output.stats.culled += 1;
                continue;
            }

            // A per-shape clip is intersected with the camera, so the renderer
            // only ever sees the part of the world that can be on screen.
            let clip = match (shape.clip, visible) {
                (Some(clip), Some(visible)) => match clip.intersection(&visible) {
                    Some(clip) => Some(clip),
                    None => {
                        output.stats.culled += 1;
                        continue;
                    }
                },
                (Some(clip), None) => Some(clip),
                (None, _) => None,
            };

            let mut vertices = shape.vertices();
            for vertex in &mut vertices {
                let world_position =
                    transform.transform_point(Vector2::new(vertex.position[0], vertex.position[1]));
                vertex.position = [world_position.x, world_position.y];
            }

            output.batch.push_shape_clipped(&vertices, clip);
            output.stats.shapes += 1;
        }

        output.stats.vertices = output.batch.vertex_count();
        output.stats.draw_calls = output.batch.draw_call_count();
    }
}

/// The world-space AABB of a shaped entity.
fn world_bounds(shape: &Shape2D, transform: &Transform2D) -> ClipRect {
    let (min, max) = shape.geometry().bounds();
    let offset = shape.pivot_offset();
    let corners = [
        Vector2::new(min.x, min.y) + offset,
        Vector2::new(max.x, min.y) + offset,
        Vector2::new(max.x, max.y) + offset,
        Vector2::new(min.x, max.y) + offset,
    ];

    let mut world_min = Vector2::new(f32::INFINITY, f32::INFINITY);
    let mut world_max = Vector2::new(f32::NEG_INFINITY, f32::NEG_INFINITY);
    for corner in corners {
        let world = transform.transform_point(corner);
        world_min.x = world_min.x.min(world.x);
        world_min.y = world_min.y.min(world.y);
        world_max.x = world_max.x.max(world.x);
        world_max.y = world_max.y.max(world.y);
    }

    ClipRect::new(world_min, world_max)
}

/// Converts the window cursor position into world-2D space once per frame.
///
/// Screen-space input is Y-down while world-2D is Y-up, and the result depends
/// on the camera's zoom, centre, and the current window size. Doing the
/// conversion here keeps physics queries and gameplay systems from repeating
/// that logic.
pub struct UpdateCursorWorld2DSystem {
    access: ComponentAccess,
}

impl UpdateCursorWorld2DSystem {
    /// Creates the cursor-to-world-2D conversion system.
    pub fn new() -> Self {
        Self {
            access: ComponentAccess::new()
                .reads::<InputCapture>()
                .reads::<CursorPosition>()
                .reads::<WindowSize>()
                .writes::<CursorWorld2D>(),
        }
    }
}

impl Default for UpdateCursorWorld2DSystem {
    fn default() -> Self {
        Self::new()
    }
}

impl System for UpdateCursorWorld2DSystem {
    fn name(&self) -> &str {
        "sys_update_cursor_world_2d"
    }

    fn access(&self) -> &ComponentAccess {
        &self.access
    }

    fn run(&mut self, world: &World, _commands: &mut Commands) {
        // A pointer owned by the UI must not also pick or trigger the world.
        if world
            .get_resource::<InputCapture>()
            .is_some_and(|capture| capture.pointer)
        {
            if let Some(mut output) = world.get_resource_mut::<CursorWorld2D>() {
                output.0 = None;
            }
            return;
        }

        let Some(cursor) = world.get_resource::<CursorPosition>() else {
            return;
        };
        let Some(window) = world.get_resource::<WindowSize>() else {
            return;
        };

        let (width, height) = (window.0.x as f32, window.0.y as f32);
        if width <= 0.0 || height <= 0.0 {
            return;
        }

        let world_position = active_camera(world).screen_to_world(
            Point2::new(cursor.0.x as f32, cursor.0.y as f32),
            width,
            height,
        );

        if let Some(mut output) = world.get_resource_mut::<CursorWorld2D>() {
            output.0 = Some(world_position);
        }
    }
}

const BACKGROUND_SHADER_SRC: &str = r#"
struct BackgroundUniform {
    color: vec4<f32>,
};

@group(0) @binding(0) var<uniform> background: BackgroundUniform;

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) color: vec4<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) vertex_index: u32) -> VertexOutput {
    var positions = array<vec2<f32>, 6>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>(1.0, -1.0),
        vec2<f32>(-1.0, 1.0),
        vec2<f32>(1.0, -1.0),
        vec2<f32>(1.0, 1.0),
        vec2<f32>(-1.0, 1.0),
    );
    var output: VertexOutput;
    let position = positions[vertex_index];
    output.clip_position = vec4<f32>(position, 0.0, 1.0);
    output.color = background.color;
    return output;
}

@fragment
fn fs_main(input: VertexOutput) -> @location(0) vec4<f32> {
    return input.color;
}
"#;

struct World2DLayer {
    renderer: Renderer2D,
    camera_buffer: Buffer,
    camera_bind_group: BindGroup,
    background_pipeline: wgpu::RenderPipeline,
    background_buffer: Buffer,
    background_bind_group: BindGroup,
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
        let background_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("2D Background Shader"),
            source: wgpu::ShaderSource::Wgsl(BACKGROUND_SHADER_SRC.into()),
        });
        let background_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("2D Background Bind Group Layout"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let background_buffer = device.create_buffer(&BufferDescriptor {
            label: Some("2D Background Buffer"),
            size: std::mem::size_of::<[f32; 4]>() as u64,
            usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let background_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("2D Background Bind Group"),
            layout: &background_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: background_buffer.as_entire_binding(),
            }],
        });
        let background_pipeline_layout =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("2D Background Pipeline Layout"),
                bind_group_layouts: &[Some(&background_layout)],
                immediate_size: 0,
            });
        let background_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("2D Background Pipeline"),
            layout: Some(&background_pipeline_layout),
            vertex: wgpu::VertexState {
                module: &background_shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                strip_index_format: None,
                front_face: wgpu::FrontFace::Ccw,
                cull_mode: None,
                unclipped_depth: false,
                polygon_mode: wgpu::PolygonMode::Fill,
                conservative: false,
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &background_shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState {
                        color: wgpu::BlendComponent {
                            src_factor: wgpu::BlendFactor::SrcAlpha,
                            dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                            operation: wgpu::BlendOperation::Add,
                        },
                        alpha: wgpu::BlendComponent {
                            src_factor: wgpu::BlendFactor::One,
                            dst_factor: wgpu::BlendFactor::Zero,
                            operation: wgpu::BlendOperation::Add,
                        },
                    }),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });

        Self {
            renderer,
            camera_buffer,
            camera_bind_group,
            background_pipeline,
            background_buffer,
            background_bind_group,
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
        if scene.is_render_empty() {
            return;
        }

        let base = ctx
            .scene_viewport
            .filter(|viewport| !viewport.is_empty())
            .map(|viewport| {
                [
                    viewport.x as f32,
                    viewport.y as f32,
                    viewport.width as f32,
                    viewport.height as f32,
                ]
            })
            .unwrap_or([0.0, 0.0, ctx.screen_size.0, ctx.screen_size.1]);
        let inset = ctx
            .ecs
            .get_resource::<Scene2DViewport>()
            .map(|viewport| *viewport)
            .filter(|viewport| !viewport.is_full());
        let (origin_x, origin_y, width, height) = match inset {
            Some(inset) => {
                let [x, y, w, h] = inset.resolve(base);
                let origin_x = x.round().max(0.0) as u32;
                let origin_y = y.round().max(0.0) as u32;
                let width = w.round().max(1.0) as u32;
                let height = h.round().max(1.0) as u32;
                (origin_x, origin_y, width as f32, height as f32)
            }
            None => (
                base[0].round() as u32,
                base[1].round() as u32,
                base[2],
                base[3],
            ),
        };
        let viewport = Some(ignit_renderer::SceneViewportRect::new(
            origin_x,
            origin_y,
            width.round().max(1.0) as u32,
            height.round().max(1.0) as u32,
        ));
        let camera = active_camera(ctx.ecs);
        let view_projection = camera.build_view_projection_matrix(width, height);
        let view_projection: [[f32; 4]; 4] = view_projection.into();
        let uniform = Camera2DUniform {
            view_proj: view_projection,
            screen_size: [width, height],
            _padding: [0.0; 2],
        };
        ctx.queue
            .write_buffer(&self.camera_buffer, 0, bytemuck::bytes_of(&uniform));
        if let Some(background) = scene.background {
            ctx.queue
                .write_buffer(&self.background_buffer, 0, bytemuck::bytes_of(&background));
        }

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

        RenderOverlayContext::apply_viewport(&mut render_pass, viewport);
        let full = [
            origin_x,
            origin_y,
            width.ceil() as u32,
            height.ceil() as u32,
        ];
        if scene.background.is_some() {
            render_pass.set_pipeline(&self.background_pipeline);
            render_pass.set_bind_group(0, &self.background_bind_group, &[]);
            render_pass.set_scissor_rect(full[0], full[1], full[2], full[3]);
            render_pass.draw(0..6, 0..1);
        }
        render_pass.set_pipeline(self.renderer.pipeline());
        render_pass.set_bind_group(0, &self.camera_bind_group, &[]);
        render_pass.set_vertex_buffer(0, self.renderer.vertex_buffer().slice(..));
        for call in &scene.batch.draw_calls {
            let scissor = match call.clip {
                Some(clip) => {
                    let Some(scissor) = clip.to_scissor(&camera, width, height) else {
                        continue;
                    };
                    [
                        scissor[0] + origin_x,
                        scissor[1] + origin_y,
                        scissor[2],
                        scissor[3],
                    ]
                }
                None => full,
            };

            render_pass.set_scissor_rect(scissor[0], scissor[1], scissor[2], scissor[3]);
            render_pass.draw(
                call.vertex_offset..call.vertex_offset + call.vertex_count,
                0..1,
            );
        }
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
    fn cursor_is_converted_to_world_space() {
        let mut world = World::new();
        world.insert_resource(Scene2DBatch::default());
        world.insert_resource(CursorWorld2D::default());

        let camera = world.spawn_entity();
        world
            .attach_component(&camera, Camera2DComponent(Camera2D::orthographic(100.0)))
            .unwrap();
        world.insert_resource(ActiveCamera2D(camera));
        world.insert_resource(WindowSize(cgmath::Vector2::new(800, 600)));

        let mut system = UpdateCursorWorld2DSystem::new();
        let mut commands = Commands::new();

        // The screen centre is the camera eye.
        world.insert_resource(CursorPosition(cgmath::Vector2::new(400.0, 300.0)));
        system.run(&world, &mut commands);
        let centre = world.get_resource::<CursorWorld2D>().unwrap().0.unwrap();
        assert!(centre.x.abs() < 1e-4, "x was {}", centre.x);
        assert!(centre.y.abs() < 1e-4, "y was {}", centre.y);

        // The top-left pixel is half a viewport away, with Y flipped.
        world.insert_resource(CursorPosition(cgmath::Vector2::new(0.0, 0.0)));
        system.run(&world, &mut commands);
        let top_left = world.get_resource::<CursorWorld2D>().unwrap().0.unwrap();
        assert!((top_left.x + 4.0).abs() < 1e-4, "x was {}", top_left.x);
        assert!((top_left.y - 3.0).abs() < 1e-4, "y was {}", top_left.y);
    }

    #[test]
    fn cursor_conversion_follows_the_active_camera() {
        let mut world = World::new();
        world.insert_resource(Scene2DBatch::default());
        world.insert_resource(CursorWorld2D::default());
        world.insert_resource(WindowSize(cgmath::Vector2::new(800, 600)));
        world.insert_resource(CursorPosition(cgmath::Vector2::new(400.0, 300.0)));

        let camera = world.spawn_entity();
        world
            .attach_component(
                &camera,
                Camera2DComponent(Camera2D::orthographic_at(Point2::new(12.0, -5.0), 50.0)),
            )
            .unwrap();
        world.insert_resource(ActiveCamera2D(camera));

        let mut system = UpdateCursorWorld2DSystem::new();
        let mut commands = Commands::new();
        system.run(&world, &mut commands);

        let cursor = world.get_resource::<CursorWorld2D>().unwrap().0.unwrap();
        assert!((cursor.x - 12.0).abs() < 1e-4, "x was {}", cursor.x);
        assert!((cursor.y + 5.0).abs() < 1e-4, "y was {}", cursor.y);
    }

    #[test]
    fn offscreen_shapes_are_culled() {
        let mut world = World::new();
        world.insert_resource(Scene2DBatch::default());
        world.insert_resource(WindowSize(cgmath::Vector2::new(800, 600)));

        let camera = world.spawn_entity();
        world
            .attach_component(&camera, Camera2DComponent(Camera2D::orthographic(100.0)))
            .unwrap();
        world.insert_resource(ActiveCamera2D(camera));

        world.spawn_bundle((
            Transform2D::from_translation(Vector2::new(0.0, 0.0)),
            Shape2D::quad(Vector2::new(1.0, 1.0), [1.0, 0.0, 0.0, 1.0]),
        ));
        world.spawn_bundle((
            Transform2D::from_translation(Vector2::new(100.0, 100.0)),
            Shape2D::quad(Vector2::new(1.0, 1.0), [0.0, 1.0, 0.0, 1.0]),
        ));

        let output = run_extract(&world);
        assert_eq!(output.stats.shapes, 1);
        assert_eq!(output.stats.culled, 1);
        assert_eq!(output.stats.vertices, 6);
    }

    #[test]
    fn a_shape_clip_intersects_the_camera() {
        let mut world = World::new();
        world.insert_resource(Scene2DBatch::default());
        world.insert_resource(WindowSize(cgmath::Vector2::new(800, 600)));

        let camera = world.spawn_entity();
        world
            .attach_component(&camera, Camera2DComponent(Camera2D::orthographic(100.0)))
            .unwrap();
        world.insert_resource(ActiveCamera2D(camera));

        let clip = ignit_2d::ClipRect::new(Vector2::new(-100.0, -2.0), Vector2::new(2.0, 2.0));
        world.spawn_bundle((
            Transform2D::from_translation(Vector2::new(0.0, 0.0)),
            Shape2D::quad(Vector2::new(1.0, 1.0), [1.0; 4]).with_clip(clip),
        ));

        let output = run_extract(&world);
        assert_eq!(output.stats.shapes, 1);
        let call = output.batch.draw_calls[0];
        let visible = call.clip.expect("clip");
        // The camera is 8 x 6 world units around the origin.
        assert!((visible.min.x + 4.0).abs() < 1e-4);
        assert!((visible.max.x - 2.0).abs() < 1e-4);
    }

    #[test]
    fn a_clip_outside_the_camera_culls_the_shape() {
        let mut world = World::new();
        world.insert_resource(Scene2DBatch::default());
        world.insert_resource(WindowSize(cgmath::Vector2::new(800, 600)));

        let camera = world.spawn_entity();
        world
            .attach_component(&camera, Camera2DComponent(Camera2D::orthographic(100.0)))
            .unwrap();
        world.insert_resource(ActiveCamera2D(camera));

        let clip = ignit_2d::ClipRect::new(Vector2::new(100.0, 100.0), Vector2::new(101.0, 101.0));
        world.spawn_bundle((
            Transform2D::from_translation(Vector2::new(0.0, 0.0)),
            Shape2D::quad(Vector2::new(1.0, 1.0), [1.0; 4]).with_clip(clip),
        ));

        let output = run_extract(&world);
        assert_eq!(output.stats.shapes, 0);
        assert_eq!(output.stats.culled, 1);
    }

    #[test]
    fn ui_capture_clears_the_world_cursor() {
        let mut world = World::new();
        world.insert_resource(Scene2DBatch::default());
        world.insert_resource(CursorWorld2D(Some(Point2::new(3.0, 4.0))));
        world.insert_resource(WindowSize(cgmath::Vector2::new(800, 600)));
        world.insert_resource(CursorPosition(Vector2::new(400.0, 300.0)));

        let camera = world.spawn_entity();
        world
            .attach_component(&camera, Camera2DComponent(Camera2D::orthographic(100.0)))
            .unwrap();
        world.insert_resource(ActiveCamera2D(camera));

        let mut system = UpdateCursorWorld2DSystem::new();
        let mut commands = Commands::new();
        system.run(&world, &mut commands);
        assert!(world.get_resource::<CursorWorld2D>().unwrap().0.is_some());

        world.insert_resource(InputCapture {
            pointer: true,
            ..InputCapture::default()
        });
        system.run(&world, &mut commands);
        assert!(
            world.get_resource::<CursorWorld2D>().unwrap().0.is_none(),
            "a UI-captured pointer must not pick the world"
        );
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
    #[test]
    fn extraction_preserves_the_scene_background() {
        let mut world = World::new();
        world.insert_resource(Scene2DBatch {
            background: Some([0.2, 0.3, 0.4, 1.0]),
            ..Scene2DBatch::default()
        });
        world.insert_resource(WindowSize(cgmath::Vector2::new(800, 600)));
        world.spawn_bundle((
            Transform2D::identity(),
            Shape2D::quad(Vector2::new(1.0, 1.0), [1.0, 0.0, 0.0, 1.0]),
        ));
        let output = run_extract(&world);
        assert_eq!(output.background, Some([0.2, 0.3, 0.4, 1.0]));
        assert_eq!(output.stats.shapes, 1);

        let empty = Scene2DBatch {
            background: Some([0.1, 0.2, 0.3, 0.5]),
            ..Scene2DBatch::default()
        };
        assert!(!empty.is_render_empty());
    }
}
