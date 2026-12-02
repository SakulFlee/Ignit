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
- Scene documents render in the central 3D viewport: click to pick, alt-drag to
  orbit, and use the wheel to zoom.
- UI documents render in the same viewport: click to select, drag to move or
  resize, alt-drag to pan, and use the wheel to zoom the canvas.
- Undo/redo history is per document, so switching tabs never mixes histories.

The standalone `Examples/ui-editor` and `Examples/scene-editor` applications
remain available for editor-specific layouts.
