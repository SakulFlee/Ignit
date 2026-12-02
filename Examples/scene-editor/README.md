# Ignit Scene Editor

Standalone editor for procedural scene RON documents.

```bash
cd Examples/scene-editor
cargo run
```

The editor docks an outliner, inspector, and diagnostics panel around the live
3D viewport. Selecting an entity in the outliner or clicking it in the viewport
drives the inspector. Alt-drag orbits the camera; the wheel changes distance.

This is the scene-side plugin for the editor work; the UI editor remains in
`Examples/ui-editor`.
