# Ignit Editor

Unified desktop editor for Ignit UI (`.ui.ron`) and procedural scene (`.ron`)
documents. Both document types live in one process, one `EditorShell`, and one
docked layout.

```bash
cd Examples/editor
cargo run
```

- The document tabs at the top switch the active document.
- The outliner, inspector, and diagnostics are shared across both types.
- Scene documents render in the central 3D viewport: click to pick, left-drag
  to pan, right-drag to orbit, press `F` to focus the selected object, and use
  the wheel to zoom.
- UI documents render in the same viewport: click to select, drag to move or
  resize, alt-drag to pan, and use the wheel to zoom the canvas.
- Undo/redo history is per document, so switching tabs never mixes histories.
- `F8` toggles the editor overlay in the editor example and in the templates.
  The toolbar `Debug` button selects the docked Performance tab in the
  standalone editor, or toggles the floating debug panels in overlay mode.
- The standalone editor docks all five debug panels (Performance, Console,
  Rendering, Animation, ECS) as bottom tabs next to Diagnostics.
- On Android and iOS the hidden editor shows a touch `Editor` button; the
  templates use the same toggle path as `F8` on desktop.
