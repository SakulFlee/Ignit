//! GPU line overlay for the scene editor transform gizmo.
//!
//! [`SceneViewport`](crate::SceneViewport) publishes world-space gizmo lines
//! through [`SceneGizmoLines`]; this module's [`LayerRenderer`] draws them on
//! top of the scene. Line geometry avoids the distorted dot-node gizmo that
//! UI rectangles produced and keeps rotation rings smooth at any size.

use ignit_app::{LayerRenderer, RenderLayer, RenderOverlayContext};
use ignit_debug_render::DebugRenderer;
use ignit_ecs::World;
use ignit_ecs_bridge::{DeviceResource, SurfaceFormatResource};
use wgpu::{Operations, RenderPassColorAttachment, RenderPassDescriptor, StoreOp};

/// World-space line segments published by the scene viewport for the gizmo.
///
/// Each entry is `[x0, y0, z0, r, g, b]` for one endpoint; consecutive pairs
/// form line segments.
#[derive(Clone, Debug, Default)]
pub struct SceneGizmoLines {
    /// Accumulated line vertices for the current frame.
    pub lines: Vec<[f32; 6]>,
}

impl SceneGizmoLines {
    /// Replaces the published lines.
    pub fn set(&mut self, lines: Vec<[f32; 6]>) {
        self.lines = lines;
    }

    /// Clears the published lines.
    pub fn clear(&mut self) {
        self.lines.clear();
    }
}

/// Registers the editor gizmo overlay when GPU resources are available.
///
/// Both the standalone scene editor and the unified editor app call this from
/// their [`Module::register_overlays`](ignit_app::Module::register_overlays)
/// implementation. It is a no-op when the device resource is missing.
pub fn register_scene_gizmo_overlay(
    ecs: &mut World,
    layer_renderers: &mut Vec<Box<dyn LayerRenderer>>,
) {
    let Some(device) = ecs.get_resource::<DeviceResource>() else {
        log::warn!("scene editor gizmo overlay: no DeviceResource, skipping registration");
        return;
    };
    let format = ecs
        .get_resource::<SurfaceFormatResource>()
        .map(|resource| resource.0)
        .unwrap_or(wgpu::TextureFormat::Bgra8UnormSrgb);
    layer_renderers.push(Box::new(SceneGizmoOverlay {
        renderer: DebugRenderer::new(&device.0, format),
    }));
}

struct SceneGizmoOverlay {
    renderer: DebugRenderer,
}

impl LayerRenderer for SceneGizmoOverlay {
    fn layer(&self) -> RenderLayer {
        RenderLayer::Debug
    }

    fn debug_name(&self) -> &str {
        "Scene Transform Gizmo"
    }

    fn is_visible(&self, ecs: &World) -> bool {
        ecs.get_resource::<SceneGizmoLines>()
            .is_some_and(|lines| !lines.lines.is_empty())
    }

    fn render(&mut self, ctx: RenderOverlayContext) {
        let Some(lines) = ctx.ecs.get_resource::<SceneGizmoLines>() else {
            return;
        };
        if lines.lines.is_empty() {
            return;
        }
        let Some(encoder) = ctx.encoder else {
            return;
        };
        let mut pass = encoder.begin_render_pass(&RenderPassDescriptor {
            label: Some("Scene Transform Gizmo Pass"),
            color_attachments: &[Some(RenderPassColorAttachment {
                view: ctx.target_view,
                resolve_target: None,
                ops: Operations {
                    load: wgpu::LoadOp::Load,
                    store: StoreOp::Store,
                },
                depth_slice: None,
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        RenderOverlayContext::apply_viewport(&mut pass, ctx.scene_viewport);
        self.renderer.set_enabled(true);
        self.renderer.render(
            &mut pass,
            ctx.camera_buffer,
            &[],
            None,
            [1.0, 1.0, 0.0],
            &lines.lines,
            false,
            ctx.queue,
        );
    }
}
