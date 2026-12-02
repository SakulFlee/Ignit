# ignit_editor

Headless editor shell for Ignit.

It owns document registration, selection and property descriptors, panel
metadata, project layout, preview surface settings, and snapshot-based
undo/redo. Document-specific editors implement `EditorDocument`; the shell does
not depend on the UI authoring model or 3D scene types.

Used by `ignit_ui_editor` and intended for future scene/editor plugins.
