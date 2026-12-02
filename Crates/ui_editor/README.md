# ignit_ui_editor

WYSIWYG editor for Ignit `.ui.ron` documents.

The editor is built with the same ECS-native UI stack as the game. Panels dock
around a centre preview viewport, and preview documents materialize through
`ignit_ui::spawn_document`, so the editor and the running game share one path.

The standalone application lives in `Examples/ui-editor`. Register
`UiRenderModule` before `UiEditorModule` so the UI update phase (input, layout,
paint) runs before the editor systems.
