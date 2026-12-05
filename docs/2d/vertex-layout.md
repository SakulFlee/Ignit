# Vertex2D and ignit_text

`ignit_2d::Vertex2D` is shared by world-2D rendering and 2D text. Text meshes
(`ignit_text::TextRenderer`) and billboard labels upload the same 40-byte vertex
layout:

| Offset | Field | Type |
|-------:|-------|------|
| 0 | `position` | `[f32; 2]` |
| 8 | `color` | `[f32; 4]` |
| 24 | `texcoord` | `[f32; 2]` |
| 32 | `shape_params` | `[f32; 2]` |

## Impact of a change

Changing the vertex format is a **cross-crate** change:

- `ignit_2d::Vertex2D::buffer_layout()` is the single source of the wgpu vertex
  layout, used by `Renderer2D` and the physics debug overlay.
- `ignit_text` builds `Vec<Vertex2D>` directly and `ignit_renderer`'s text
  renderer uploads it through the same layout.
- `ignit_billboard` uses text meshes for world labels.
- WGSL shaders in `ignit_renderer` and `ignit_shader_2d` index the attributes by
  location. Adding or reordering fields requires a shader change too.

Keep `texcoord` even though world-2D does not sample a texture: removing it
would break text and billboard rendering. If the format must grow, append fields
after `shape_params` so existing locations stay stable.

## Migration checklist

1. Update `Vertex2D`, `buffer_layout()`, and the size test.
2. Update the 2D and text WGSL vertex inputs.
3. Update every constructor call site (`new`, `with_texcoord`, `full`).
4. Run `cargo test -p ignit_2d -p ignit_text -p ignit_renderer`.
5. Re-run the all-in-one example and check label text and billboards.
