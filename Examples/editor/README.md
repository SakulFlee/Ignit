# Ignit Editor

Unified desktop editor for Ignit UI (`.ui.ron`) and procedural scene (`.ron`)
documents. Both document types live in one process, one `EditorShell`, and one
docked layout.

```bash
cd Examples/editor
cargo run
```

- Document tabs inside the centre viewport switch between open scene and UI
  documents; each tab shows a dirty marker and closes from its own `×` button.
  Double-clicking a scene or UI document in Project Explorer opens it in a new
  tab (or activates the existing tab for the same path).
- The outliner and inspector are shared across both types.
- Scene documents render in the central 3D viewport: click to pick, left-drag
  to pan, right-drag to orbit, press `F` to focus the selected object, and use
  the wheel to zoom. Press `G` (or View → Free-flight Camera) for a continuous
  WASD/QE free-flight camera: Shift boosts, the wheel changes speed, and `Esc`
  returns to orbit. `F` still frames the selection while flying.
- UI documents render in the same viewport: click to select, drag to move or
  resize, alt-drag to pan, and use the wheel to zoom the canvas.
- Undo/redo history and view state are per document, so switching tabs never
  mixes histories or camera/canvas state. Only the active tab's preview is
  realized.
- Closing a dirty tab or exiting with unsaved documents opens a Save/Discard/
  Cancel prompt; `Esc` cancels without changing the document.
- The File/Edit/Scene/View/Help menus and Save/Close/Exit controls live in the
  Project Explorer header; there is no global top bar.
- `F1` toggles the editor overlay in the editor example and in the templates.
- `F2`–`F7` open the optional Performance, Console, Rendering, Animation,
  ECS, and Pipeline windows. They start closed and dock next to the Outliner
  and Inspector.
- There is no separate Diagnostics panel; load/save failures post notifications
  and are written to the Console log.
- On Android and iOS the hidden editor shows a touch `Editor` button.
