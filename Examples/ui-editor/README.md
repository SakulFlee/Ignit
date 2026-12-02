# Ignit UI Editor

Standalone WYSIWYG editor for Ignit `.ui.ron` documents, built with the ECS-native UI.

```bash
cd Examples/ui-editor
cargo run
```

The editor opens `Assets/Scenes/editor_demo.ui.ron` by default and persists the
dock layout, theme, and project layout as `editor_layout.ron`, `editor_theme.ron`,
and `editor_project.ron` in the working directory.

Panels dock around a centre viewport: outliner and themes on the left, inspector
on the right, and diagnostics at the bottom. Drag a panel title to re-dock it,
drag a splitter to resize, Ctrl-click a tab to close it, and drag tabs to reorder.

Shortcuts: Ctrl+S save, Ctrl+Z undo, Ctrl+Shift+Z / Ctrl+Y redo, Delete removes
the selected node, Escape leaves play mode. The canvas supports selection,
absolutely-positioned drag/resize, wheel zoom, Alt-drag pan, device presets, and
a play-mode toggle.
