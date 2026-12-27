# Custom overlays and render layers

Modules can draw above the 3D scene by registering a `LayerRenderer`. Ignit
uses this hook for the UI, debug overlays, physics lines, and editor chrome; you
can use it the same way for custom HUDs, gizmos, or debug drawing.

## How the runtime calls a layer renderer

`Module::register_overlays` receives the ECS world and a mutable list of
`LayerRenderer`s after `setup`. Each renderer declares:

- **A `RenderLayer`** — where in the conceptual order it draws. The runtime sorts
  renderers by layer; UI is `RenderLayer::UI`.
- **An `OverlaySubmission` mode** — how its commands reach the queue:
  - `MainEncoder`: records into the shared scene command encoder. The renderer
    receives `ctx.encoder` and does not submit.
  - `MainSubmit`: records its own command buffer with `render_main_submit`, which
    the runtime merges into the scene submission. This keeps one `queue.submit`
    per frame and is what the UI uses.
  - `Owned`: owns and submits its own command buffer after the scene submission.
    Owned layers always run after all main-encoder and main-submit layers,
    regardless of `RenderLayer` order.
- **`render` / `render_main_submit`** — draw into the provided target. The
  `RenderOverlayContext` carries the target view, camera buffer, device, queue,
  read-only ECS access, screen size, optional scene depth view, and the optional
  inset `SceneViewportRect` when panels are docked around the scene.

Read-only ECS access is deliberate: overlays draw from realized/current state
and never mutate the world during rendering.

## Drawing into the scene viewport

When docking is enabled, the 3D scene occupies an inset rectangle of the
surface. World-space overlays must apply the same viewport so their projection
and clipping match the scene. Call `RenderOverlayContext::apply_viewport(pass,
ctx.scene_viewport)` on the pass, and use `ctx.depth_view` with depth testing if
the overlay should be occluded by scene geometry.

## Examples in the engine

- **UI** — `ignit_ui_render::UiLayerRenderer` implements `MainSubmit` at
  `RenderLayer::UI`. It turns the UI draw list into one batched overlay pass and
  also registers the offscreen scene viewport texture when the viewport floats.
- **Debug lines** — `ignit_debug_render` provides the generic line overlay;
  `PhysicsDebug3D` fills `DebugLineSegments` from physics snapshots and the
  debug renderer draws them.
- **2D** — `Renderer2D` is a separate renderer path for 2D scenes; it runs with
  the main renderer rather than through the layer renderer list. `PhysicsDebug2D`
  draws through it.

## A small renderer

```rust
# extern crate ignit;
use ignit::app::render_overlay::{
    LayerRenderer, OverlaySubmission, RenderOverlayContext,
};

struct Crosshair;

impl LayerRenderer for Crosshair {
    fn layer(&self) -> ignit::app::RenderLayer {
        ignit::app::RenderLayer::UI
    }

    fn debug_name(&self) -> &str {
        "crosshair"
    }

    fn submission(&self) -> OverlaySubmission {
        OverlaySubmission::MainEncoder
    }

    fn render(&mut self, ctx: RenderOverlayContext) {
        // Record a pass into ctx.encoder using ctx.camera_buffer and
        // ctx.screen_size, or draw a fullscreen/textured overlay here.
        let _ = ctx;
    }
}
```

Register it from `Module::register_overlays`:

```rust
# extern crate ignit;
# use ignit::app::render_overlay::{
#     LayerRenderer, OverlaySubmission, RenderOverlayContext,
# };
# struct Crosshair;
# impl LayerRenderer for Crosshair {
#     fn layer(&self) -> ignit::app::RenderLayer { ignit::app::RenderLayer::UI }
#     fn debug_name(&self) -> &str { "crosshair" }
#     fn submission(&self) -> OverlaySubmission { OverlaySubmission::MainEncoder }
#     fn render(&mut self, _ctx: RenderOverlayContext) {}
# }
# struct Game;
impl ignit::app::Module for Game {
#     fn setup(
#         &self,
#         _ecs: &mut ignit::ecs::World,
#         _device: &ignit::wgpu::Device,
#         _queue: &ignit::wgpu::Queue,
#     ) -> Vec<Box<dyn ignit::ecs::System>> {
#         vec![]
#     }
    fn register_overlays(
        &self,
        _ecs: &mut ignit::ecs::World,
        layer_renderers: &mut Vec<Box<dyn ignit::app::render_overlay::LayerRenderer>>,
    ) {
        layer_renderers.push(Box::new(Crosshair));
    }
}
```

The API reference lists the exact traits and types under
[`ignit::app::render_overlay`](https://docs.rs/ignit/latest/ignit/app/render_overlay/index.html).

## Practical notes

- Prefer `MainSubmit` when your overlay already records a command buffer; it
  keeps the frame to one submission while still drawing after the scene.
- Use the context's `device` and `queue` for transient resources; do not cache
  target views across frames, since resize and viewport changes replace them.
- Keep ECS access short and read-only; if an overlay needs to update state, do
  it in a system before rendering, not in the renderer.
- Overlays follow the same viewport inset as the scene, but 2D, UI, and text
  render at native surface resolution.
