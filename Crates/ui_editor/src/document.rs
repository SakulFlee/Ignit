//! `EditorDocument` implementation for versioned UI documents.

use std::collections::HashSet;
use std::path::Path;

use ignit_editor::{
    Diagnostic, EditorCommand, EditorDocument, OutlinerItem, PropertyDescriptor, PropertyKind,
    PropertyValue, Selection, Snapshot,
};
use ignit_scene_document::{SceneDocument, SceneKind, SceneLayer, layers};
use ignit_serialization::DocumentFormat;
use ignit_ui::{
    UI_DOCUMENT_VERSION, UiBorder, UiColor, UiCorners, UiDimension, UiDocument, UiDocumentNode,
    UiEdges, UiId, UiLayout, UiLengthPercentage, UiPosition, UiStyle, UiText, UiTextStyle,
    UiTextWrap, UiWidgetSpec,
};

#[derive(Clone, Debug)]
struct EditorSnapshot {
    document: UiDocument,
    layers: Vec<SceneLayer>,
    selection: Selection,
    revision: u64,
    dirty: bool,
    diagnostics: Vec<Diagnostic>,
}

/// One editable UI document.
pub struct UiEditorDocument {
    document: UiDocument,
    layers: Vec<SceneLayer>,
    path: Option<String>,
    title: String,
    selection: Selection,
    revision: u64,
    dirty: bool,
    diagnostics: Vec<Diagnostic>,
}

impl UiEditorDocument {
    /// Wraps an existing [`UiDocument`] in an editor document.
    ///
    /// The initial selection is empty, the document is clean, and validation
    /// diagnostics are recorded immediately.
    ///
    /// # Examples
    ///
    /// ```
    /// use ignit_ui::{UI_DOCUMENT_VERSION, UiDocument, UiDocumentNode};
    /// use ignit_ui_editor::UiEditorDocument;
    ///
    /// let document = UiEditorDocument::new(UiDocument {
    ///     version: UI_DOCUMENT_VERSION,
    ///     roots: vec![UiDocumentNode::new("screen")],
    /// });
    /// assert_eq!(document.document().roots[0].id.as_str(), "screen");
    /// ```
    pub fn new(document: UiDocument) -> Self {
        let mut diagnostics = Vec::new();
        if let Err(error) = document.validate() {
            diagnostics.push(Diagnostic::error(error));
        }
        Self {
            document,
            layers: Vec::new(),
            path: None,
            title: "Untitled UI".to_string(),
            selection: Selection::none(),
            revision: 1,
            dirty: false,
            diagnostics,
        }
    }

    /// Wraps a unified scene document, requiring UI content.
    pub fn from_scene_document(document: SceneDocument) -> Result<Self, String> {
        if document.kind != SceneKind::Ui {
            return Err(format!(
                "expected a UI scene document, found {}",
                document.kind
            ));
        }
        let ui = document
            .as_ui()
            .cloned()
            .ok_or_else(|| "scene document does not contain UI content".to_string())?;
        let layers = document.layers;
        let mut editor = Self::new(ui);
        editor.layers = layers;
        editor.refresh_diagnostics();
        Ok(editor)
    }

    /// Parses a document source string in the given serialization `format`.
    ///
    /// Unified scene documents and legacy `UiDocument` sources are accepted.
    /// Returns a formatted error message when the source cannot be parsed.
    pub fn from_source(source: &str, format: DocumentFormat) -> Result<Self, String> {
        let document =
            SceneDocument::from_source(source, format).map_err(|error| error.to_string())?;
        Self::from_scene_document(document)
    }

    /// Parses a canonical RON document source string.
    ///
    /// # Examples
    ///
    /// ```
    /// use ignit_ui::{UI_DOCUMENT_VERSION, UiDocument, UiDocumentNode};
    /// use ignit_ui_editor::UiEditorDocument;
    ///
    /// let original = UiEditorDocument::new(UiDocument {
    ///     version: UI_DOCUMENT_VERSION,
    ///     roots: vec![UiDocumentNode::new("screen")],
    /// });
    /// let source = original.to_ron().unwrap();
    /// let document = UiEditorDocument::from_ron(&source).unwrap();
    /// assert_eq!(document.document().roots[0].id.as_str(), "screen");
    /// ```
    pub fn from_ron(source: &str) -> Result<Self, String> {
        Self::from_source(source, DocumentFormat::Ron)
    }

    /// Loads a UI document from a filesystem path or the asset file manager.
    ///
    /// The serialization format is selected from the path extension. The
    /// loaded path becomes the document's path and title.
    pub fn load(path: impl AsRef<Path>) -> Result<Self, String> {
        let path = path.as_ref();
        let document = SceneDocument::load(path).map_err(|error| error.to_string())?;
        let mut document = Self::from_scene_document(document)?;
        document.set_path(path.to_string_lossy().into_owned());
        Ok(document)
    }

    /// Builds the unified scene document envelope for this editor document.
    pub fn to_document(&self) -> SceneDocument {
        SceneDocument::ui(self.document.clone()).with_layers(self.layers.clone())
    }

    /// Ordered layer references attached to this UI scene.
    pub fn layers(&self) -> &[SceneLayer] {
        &self.layers
    }

    /// Adds a visible layer reference for `path`, returning its outliner ID.
    pub fn add_layer(&mut self, path: &str) -> Result<String, String> {
        let layer = layers::layer_for_path(&self.layers, path);
        let id = layer.id.clone();
        let mut candidate = self.layers.clone();
        candidate.push(layer);
        ignit_scene_document::validate_scene_layers(&candidate, self.path.as_deref())
            .map_err(|error| error.to_string())?;
        self.layers = candidate;
        let selection = layers::layer_selection_id(&id);
        self.selection = Selection::single(selection.clone());
        self.touch();
        self.refresh_diagnostics();
        Ok(selection)
    }

    /// Borrows the underlying [`UiDocument`].
    pub fn document(&self) -> &UiDocument {
        &self.document
    }

    /// Mutably borrows the underlying [`UiDocument`].
    ///
    /// Callers that modify the tree directly should use
    /// [`ignit_editor::EditorDocument`] commands or snapshot restoration when
    /// dirty tracking and diagnostics are required.
    pub fn document_mut(&mut self) -> &mut UiDocument {
        &mut self.document
    }

    /// Filesystem or asset path the document was loaded from or saved to.
    pub fn path(&self) -> Option<&str> {
        self.path.as_deref()
    }

    /// Sets the document path and derives its title from the file name.
    pub fn set_path(&mut self, path: impl Into<String>) {
        let path = path.into();
        let title = Path::new(&path)
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.clone());
        self.path = Some(path);
        self.title = title;
    }

    /// Serializes the document to a string in the given `format`.
    ///
    /// # Examples
    ///
    /// ```
    /// use ignit_serialization::DocumentFormat;
    /// use ignit_ui::{UI_DOCUMENT_VERSION, UiDocument, UiDocumentNode};
    /// use ignit_ui_editor::UiEditorDocument;
    ///
    /// let document = UiEditorDocument::new(UiDocument {
    ///     version: UI_DOCUMENT_VERSION,
    ///     roots: vec![UiDocumentNode::new("screen")],
    /// });
    /// let json = document.to_source(DocumentFormat::Json).unwrap();
    /// assert!(json.contains("\"screen\""));
    /// ```
    pub fn to_source(&self, format: DocumentFormat) -> Result<String, String> {
        let document = self.to_document();
        document.validate().map_err(|error| error.to_string())?;
        document
            .to_source(format)
            .map_err(|error| error.to_string())
    }

    /// Serializes the document to its canonical RON representation.
    ///
    /// # Examples
    ///
    /// ```
    /// use ignit_editor::EditorDocument;
    /// use ignit_ui::{UI_DOCUMENT_VERSION, UiDocument, UiDocumentNode};
    /// use ignit_ui_editor::UiEditorDocument;
    ///
    /// let document = UiEditorDocument::new(UiDocument {
    ///     version: UI_DOCUMENT_VERSION,
    ///     roots: vec![UiDocumentNode::new("screen")],
    /// });
    /// let ron = document.to_ron().unwrap();
    /// let round_trip = UiEditorDocument::from_ron(&ron).unwrap();
    /// assert_eq!(round_trip.outliner().len(), 1);
    /// ```
    pub fn to_ron(&self) -> Result<String, String> {
        self.to_source(DocumentFormat::Ron)
    }

    /// Finds the currently selected document node, if the selection is valid.
    pub fn selected_node(&self) -> Option<&UiDocumentNode> {
        let id = self.selection.primary()?;
        find_node(&self.document.roots, id)
    }

    /// Mutably finds the currently selected document node, if the selection is
    /// valid.
    pub fn selected_node_mut(&mut self) -> Option<&mut UiDocumentNode> {
        let id = self.selection.primary()?.to_string();
        find_node_mut(&mut self.document.roots, &id)
    }

    fn touch(&mut self) {
        self.revision = self.revision.wrapping_add(1);
        self.dirty = true;
    }

    fn refresh_diagnostics(&mut self) {
        self.diagnostics.clear();
        if let Err(error) = self.document.validate() {
            self.diagnostics.push(Diagnostic::error(error));
        }
        if let Err(error) =
            ignit_scene_document::validate_scene_layers(&self.layers, self.path.as_deref())
        {
            self.diagnostics.push(Diagnostic::error(error.to_string()));
        }
        if self.document.version > UI_DOCUMENT_VERSION {
            self.diagnostics.push(Diagnostic::error(format!(
                "document version {} is newer than {}",
                self.document.version, UI_DOCUMENT_VERSION
            )));
        }
    }

    fn unique_id(&self, base: &str) -> String {
        let mut ids = HashSet::new();
        collect_ids(&self.document.roots, &mut ids);
        if !ids.contains(base) {
            return base.to_string();
        }
        for index in 2.. {
            let candidate = format!("{base}_{index}");
            if !ids.contains(&candidate) {
                return candidate;
            }
        }
        unreachable!()
    }

    fn rename(&mut self, from: &str, to: &str) -> Result<(), String> {
        if from == to {
            return Ok(());
        }
        if to.trim().is_empty() {
            return Err("node ID cannot be empty".to_string());
        }
        let mut ids = HashSet::new();
        collect_ids(&self.document.roots, &mut ids);
        if ids.contains(to) {
            return Err(format!("duplicate UI node ID '{to}'"));
        }
        let node = find_node_mut(&mut self.document.roots, from)
            .ok_or_else(|| format!("unknown node '{from}'"))?;
        node.id = UiId::from(to);
        self.selection = Selection::single(to);
        self.touch();
        Ok(())
    }

    fn selected_layout_mut(&mut self) -> Result<&mut UiLayout, String> {
        self.selected_node_mut()
            .map(|node| &mut node.layout)
            .ok_or_else(|| "no node selected".to_string())
    }

    fn selected_style_mut(&mut self) -> Result<&mut UiStyle, String> {
        self.selected_node_mut()
            .map(|node| &mut node.style)
            .ok_or_else(|| "no node selected".to_string())
    }

    fn ensure_widget(&mut self, kind: &str) -> Result<(), String> {
        let node = self
            .selected_node_mut()
            .ok_or_else(|| "no node selected".to_string())?;
        let current = node.widget.take();
        node.widget = match kind {
            "none" | "None" | "" => None,
            "button" | "Button" => Some(UiWidgetSpec::Button {
                label: current
                    .as_ref()
                    .and_then(widget_label)
                    .unwrap_or_else(|| "Button".to_string()),
            }),
            "toggle" | "Toggle" => Some(UiWidgetSpec::Toggle { on: true }),
            "checkbox" | "Checkbox" => Some(UiWidgetSpec::Checkbox { checked: true }),
            "slider" | "Slider" => Some(UiWidgetSpec::Slider {
                value: 0.5,
                min: 0.0,
                max: 1.0,
            }),
            "text_box" | "TextBox" => Some(UiWidgetSpec::TextBox {
                value: String::new(),
                placeholder: "Type here".to_string(),
                multiline: false,
                numeric: false,
                drag_step: None,
                drag_min: None,
                drag_max: None,
                drag_integer: false,
                read_only: false,
            }),
            "progress" | "ProgressBar" => Some(UiWidgetSpec::ProgressBar { value: 0.5 }),
            "dropdown" | "Dropdown" => Some(UiWidgetSpec::Dropdown {
                options: vec!["Option 1".into(), "Option 2".into()],
                selected: 0,
                open: false,
            }),
            "list_box" | "ListBox" => Some(UiWidgetSpec::ListBox {
                items: vec!["Item 1".into(), "Item 2".into()],
                selected: 0,
            }),
            "tabs" | "Tabs" => Some(UiWidgetSpec::Tabs {
                tabs: vec!["Tab 1".into(), "Tab 2".into()],
                active: 0,
                contents: Vec::new(),
            }),
            "collapsible" | "Collapsible" => Some(UiWidgetSpec::Collapsible {
                open: true,
                content: None,
            }),
            "floating_window" | "FloatingWindow" => Some(UiWidgetSpec::FloatingWindow {
                title: "Window".into(),
                open: true,
            }),
            "divider" | "Divider" => Some(UiWidgetSpec::Divider),
            other => return Err(format!("unknown widget kind '{other}'")),
        };
        self.touch();
        Ok(())
    }

    fn apply_layout_property(&mut self, id: &str, value: PropertyValue) -> Result<bool, String> {
        if !id.starts_with("layout.") {
            return Ok(false);
        }
        let number = value.number().ok_or("expected a number")? as f32;
        let layout = self.selected_layout_mut()?;
        match id {
            "layout.x" => {
                layout.inset.left = UiDimension::Length(number);
                layout.inset.right = UiDimension::Auto;
            }
            "layout.y" => {
                layout.inset.top = UiDimension::Length(number);
                layout.inset.bottom = UiDimension::Auto;
            }
            "layout.width" => layout.width = UiDimension::Length(number.max(0.0)),
            "layout.height" => layout.height = UiDimension::Length(number.max(0.0)),
            "layout.padding" => {
                layout.padding = UiEdges::all(UiLengthPercentage::Length(number.max(0.0)));
            }
            "layout.gap" => {
                layout.gap = ignit_ui::UiGap {
                    width: UiLengthPercentage::Length(number.max(0.0)),
                    height: UiLengthPercentage::Length(number.max(0.0)),
                };
            }
            "layout.grow" => layout.flex_grow = number.max(0.0),
            "layout.position" => {
                let text = value.text().unwrap_or_default();
                layout.position = if text.eq_ignore_ascii_case("absolute") {
                    UiPosition::Absolute
                } else {
                    UiPosition::Relative
                };
            }
            "layout.direction" => {
                layout.direction = match value.text().unwrap_or_default() {
                    "Row" | "row" => ignit_ui::UiFlexDirection::Row,
                    "RowReverse" => ignit_ui::UiFlexDirection::RowReverse,
                    "ColumnReverse" => ignit_ui::UiFlexDirection::ColumnReverse,
                    _ => ignit_ui::UiFlexDirection::Column,
                };
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    fn apply_style_property(&mut self, id: &str, value: PropertyValue) -> Result<bool, String> {
        if !id.starts_with("style.") {
            return Ok(false);
        }
        match id {
            "style.background" => {
                let color = value.color().ok_or("expected a colour")?;
                self.selected_style_mut()?.background = Some(UiColor::rgba(color));
            }
            "style.opacity" => {
                let number = value.number().ok_or("expected a number")? as f32;
                self.selected_style_mut()?.opacity = Some(number.clamp(0.0, 1.0));
            }
            "style.radius" => {
                let number = value.number().ok_or("expected a number")? as f32;
                self.selected_style_mut()?.radius = UiCorners::all(number.max(0.0));
            }
            "style.classes" => {
                let classes = value
                    .text()
                    .unwrap_or_default()
                    .split(|character: char| character == ',' || character.is_whitespace())
                    .filter(|class| !class.is_empty())
                    .map(str::to_string)
                    .collect();
                self.selected_style_mut()?.classes = classes;
            }
            "style.border_width" => {
                let number = value.number().ok_or("expected a number")? as f32;
                let style = self.selected_style_mut()?;
                let mut border = style.border.clone().unwrap_or_else(UiBorder::default);
                border.width = number.max(0.0);
                style.border = Some(border);
            }
            "style.visible" => {
                let visible = value.bool().ok_or("expected a boolean")?;
                self.selected_style_mut()?.visible = Some(visible);
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    fn apply_text_property(&mut self, id: &str, value: PropertyValue) -> Result<bool, String> {
        if !id.starts_with("text.") {
            return Ok(false);
        }
        match id {
            "text.value" => {
                let text = value.text().unwrap_or_default().to_string();
                let node = self
                    .selected_node_mut()
                    .ok_or_else(|| "no node selected".to_string())?;
                node.text = Some(UiText::new(text));
            }
            "text.size" => {
                let number = value.number().ok_or("expected a number")? as f32;
                let node = self
                    .selected_node_mut()
                    .ok_or_else(|| "no node selected".to_string())?;
                node.style
                    .text
                    .get_or_insert_with(UiTextStyle::default)
                    .size = number.max(1.0);
            }
            "text.weight" => {
                let number = value.number().ok_or("expected a number")? as u16;
                let node = self
                    .selected_node_mut()
                    .ok_or_else(|| "no node selected".to_string())?;
                node.style
                    .text
                    .get_or_insert_with(UiTextStyle::default)
                    .weight = number.clamp(100, 900);
            }
            "text.color" => {
                let color = value.color().ok_or("expected a colour")?;
                let node = self
                    .selected_node_mut()
                    .ok_or_else(|| "no node selected".to_string())?;
                node.style
                    .text
                    .get_or_insert_with(UiTextStyle::default)
                    .color = UiColor::rgba(color);
            }
            "text.wrap" => {
                let wrap = match value.text().unwrap_or_default() {
                    "NoWrap" => UiTextWrap::NoWrap,
                    "Glyph" => UiTextWrap::Glyph,
                    _ => UiTextWrap::Word,
                };
                let node = self
                    .selected_node_mut()
                    .ok_or_else(|| "no node selected".to_string())?;
                node.style
                    .text
                    .get_or_insert_with(UiTextStyle::default)
                    .wrap = wrap;
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    fn apply_action_property(&mut self, id: &str, value: PropertyValue) -> Result<bool, String> {
        if !id.starts_with("action.") {
            return Ok(false);
        }
        match id {
            "action.name" => {
                let name = value.text().unwrap_or_default().trim().to_string();
                let node = self
                    .selected_node_mut()
                    .ok_or_else(|| "no node selected".to_string())?;
                if name.is_empty() {
                    node.action = None;
                } else {
                    node.action = Some(ignit_ui::UiAction::new(name));
                }
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    fn apply_image_property(&mut self, id: &str, value: PropertyValue) -> Result<bool, String> {
        if !id.starts_with("image.") {
            return Ok(false);
        }
        match id {
            "image.texture" => {
                let texture = value.text().unwrap_or_default().to_string();
                let node = self
                    .selected_node_mut()
                    .ok_or_else(|| "no node selected".to_string())?;
                node.image = if texture.is_empty() {
                    None
                } else {
                    Some(ignit_ui::UiImage::new(texture))
                };
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    fn apply_widget_property(&mut self, id: &str, value: PropertyValue) -> Result<bool, String> {
        if !id.starts_with("widget.") {
            return Ok(false);
        }
        if id == "widget.kind" {
            self.ensure_widget(value.text().unwrap_or_default())?;
            return Ok(true);
        }
        let node = self
            .selected_node_mut()
            .ok_or_else(|| "no node selected".to_string())?;
        let Some(widget) = node.widget.as_mut() else {
            return Ok(false);
        };
        match (id, widget) {
            ("widget.label", UiWidgetSpec::Button { label }) => {
                *label = value.text().unwrap_or_default().to_string();
            }
            ("widget.title", UiWidgetSpec::FloatingWindow { title, .. }) => {
                *title = value.text().unwrap_or_default().to_string();
            }
            ("widget.on", UiWidgetSpec::Toggle { on }) => {
                *on = value.bool().unwrap_or(false);
            }
            ("widget.on", UiWidgetSpec::Checkbox { checked }) => {
                *checked = value.bool().unwrap_or(false);
            }
            ("widget.open", UiWidgetSpec::FloatingWindow { open, .. })
            | ("widget.open", UiWidgetSpec::Collapsible { open, .. })
            | ("widget.open", UiWidgetSpec::Dropdown { open, .. }) => {
                *open = value.bool().unwrap_or(false);
            }
            ("widget.value", UiWidgetSpec::Slider { value: slider, .. }) => {
                *slider = value.number().unwrap_or(0.0) as f32;
            }
            ("widget.value", UiWidgetSpec::ProgressBar { value: progress }) => {
                *progress = value.number().unwrap_or(0.0) as f32;
            }
            ("widget.value", UiWidgetSpec::TextBox { value: text, .. }) => {
                *text = value.text().unwrap_or_default().to_string();
            }
            ("widget.placeholder", UiWidgetSpec::TextBox { placeholder, .. }) => {
                *placeholder = value.text().unwrap_or_default().to_string();
            }
            ("widget.multiline", UiWidgetSpec::TextBox { multiline, .. }) => {
                *multiline = value.bool().unwrap_or(false);
            }
            ("widget.numeric", UiWidgetSpec::TextBox { numeric, .. }) => {
                *numeric = value.bool().unwrap_or(false);
            }
            ("widget.min", UiWidgetSpec::Slider { min, .. }) => {
                *min = value.number().unwrap_or(0.0) as f32;
            }
            ("widget.max", UiWidgetSpec::Slider { max, .. })
            | ("widget.max", UiWidgetSpec::Sparkline { max, .. })
            | ("widget.max", UiWidgetSpec::Graph { max, .. }) => {
                *max = value.number().unwrap_or(1.0) as f32;
            }
            ("widget.options", UiWidgetSpec::Dropdown { options, .. })
            | ("widget.options", UiWidgetSpec::RadioGroup { options, .. }) => {
                let values: Vec<String> = value
                    .text()
                    .unwrap_or_default()
                    .split('|')
                    .map(str::trim)
                    .filter(|item| !item.is_empty())
                    .map(str::to_string)
                    .collect();
                if !values.is_empty() {
                    *options = values;
                }
            }
            ("widget.options", UiWidgetSpec::ListBox { items, .. }) => {
                let values: Vec<String> = value
                    .text()
                    .unwrap_or_default()
                    .split('|')
                    .map(str::trim)
                    .filter(|item| !item.is_empty())
                    .map(str::to_string)
                    .collect();
                if !values.is_empty() {
                    *items = values;
                }
            }
            ("widget.options", UiWidgetSpec::Tabs { tabs, .. }) => {
                let values: Vec<String> = value
                    .text()
                    .unwrap_or_default()
                    .split('|')
                    .map(str::trim)
                    .filter(|item| !item.is_empty())
                    .map(str::to_string)
                    .collect();
                if !values.is_empty() {
                    *tabs = values;
                }
            }
            ("widget.selected", UiWidgetSpec::Tabs { active, .. }) => {
                *active = value.integer().unwrap_or(0).max(0) as usize;
            }
            ("widget.selected", UiWidgetSpec::Dropdown { selected, .. })
            | ("widget.selected", UiWidgetSpec::ListBox { selected, .. })
            | ("widget.selected", UiWidgetSpec::RadioGroup { selected, .. }) => {
                *selected = value.integer().unwrap_or(0).max(0) as usize;
            }
            _ => return Ok(false),
        }
        Ok(true)
    }
}

impl EditorDocument for UiEditorDocument {
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }

    fn kind(&self) -> &'static str {
        "ui"
    }

    fn title(&self) -> String {
        self.title.clone()
    }

    fn snapshot(&self) -> Snapshot {
        Snapshot::new(EditorSnapshot {
            document: self.document.clone(),
            layers: self.layers.clone(),
            selection: self.selection.clone(),
            revision: self.revision,
            dirty: self.dirty,
            diagnostics: self.diagnostics.clone(),
        })
    }

    fn restore(&mut self, snapshot: Snapshot) -> Result<(), String> {
        let snapshot = snapshot
            .get::<EditorSnapshot>()
            .ok_or("snapshot does not belong to a UI document")?;
        self.document = snapshot.document;
        self.layers = snapshot.layers;
        self.selection = snapshot.selection;
        self.revision = snapshot.revision;
        self.dirty = snapshot.dirty;
        self.diagnostics = snapshot.diagnostics;
        if let Err(error) = self.document.validate() {
            self.diagnostics.push(Diagnostic::error(error));
        }
        Ok(())
    }

    fn state_revision(&self) -> u64 {
        self.revision
    }

    fn is_dirty(&self) -> bool {
        self.dirty
    }

    fn mark_saved(&mut self) {
        self.dirty = false;
    }

    fn save_to(&mut self, path: &str) -> Result<(), String> {
        let canonical = self.to_source(DocumentFormat::from_path(path))?;
        ignit_editor::atomic_write(Path::new(path), &canonical).map_err(|error| {
            let message = format!("saving '{path}' failed: {error}");
            self.diagnostics.push(Diagnostic::error(message.clone()));
            message
        })?;
        self.set_path(path);
        self.refresh_diagnostics();
        Ok(())
    }

    fn outliner(&self) -> Vec<OutlinerItem> {
        let mut items = Vec::new();
        let root_count = self.document.roots.len();
        for (index, root) in self.document.roots.iter().enumerate() {
            flatten_outliner(root, 0, &[], index + 1 == root_count, &mut items);
        }
        if !self.layers.is_empty() {
            if !items.is_empty() {
                layers::link_appended_layers(&mut items);
            }
            items.extend(layers::outliner_items(&self.layers));
        }
        items
    }

    fn selection(&self) -> Selection {
        self.selection.clone()
    }

    fn set_selection(&mut self, selection: Selection) {
        self.selection = selection;
        if let Some(id) = self.selection.primary()
            && !layers::is_layer_selected(&self.layers, id)
            && find_node(&self.document.roots, id).is_none()
        {
            self.selection = Selection::none();
        }
    }

    fn properties(&self) -> Vec<PropertyDescriptor> {
        if let Some(selection) = self.selection.primary()
            && let Some(layer) = layers::selected_layer(&self.layers, selection)
        {
            return layers::properties(layer);
        }
        let Some(node) = self.selected_node() else {
            return Vec::new();
        };
        properties_for(node)
    }

    fn set_property(&mut self, id: &str, value: PropertyValue) -> Result<(), String> {
        if let Some(selection) = self.selection.primary().map(str::to_string) {
            let renamed_id =
                (id == "layer.id").then(|| value.text().unwrap_or_default().trim().to_string());
            if layers::set_property(&mut self.layers, &selection, id, &value)? {
                if let Some(new_id) = renamed_id {
                    self.selection = Selection::single(layers::layer_selection_id(&new_id));
                }
                self.touch();
                self.refresh_diagnostics();
                return Ok(());
            }
        }
        if id == "node.id" {
            let from = self
                .selection
                .primary()
                .ok_or_else(|| "no node selected".to_string())?
                .to_string();
            let to = value.text().unwrap_or_default().to_string();
            return self.rename(&from, &to);
        }
        let handled = self.apply_layout_property(id, value.clone())?
            || self.apply_style_property(id, value.clone())?
            || self.apply_text_property(id, value.clone())?
            || self.apply_action_property(id, value.clone())?
            || self.apply_image_property(id, value.clone())?
            || self.apply_widget_property(id, value)?;
        if !handled {
            return Err(format!("unknown UI property '{id}'"));
        }
        self.touch();
        self.refresh_diagnostics();
        Ok(())
    }

    fn command(&mut self, command: EditorCommand) -> Result<(), String> {
        let selected = self.selection.primary().map(str::to_string);
        match command {
            EditorCommand::AddItem => {
                let id = self.unique_id("node");
                let mut node = UiDocumentNode::new(id.as_str())
                    .layout(UiLayout::default().size(180.0, 40.0))
                    .style(UiStyle::default().class("panel"));
                node.text = Some(UiText::new("New node"));
                match selected {
                    Some(selected) => {
                        let parent = find_node_mut(&mut self.document.roots, &selected)
                            .ok_or_else(|| format!("unknown node '{selected}'"))?;
                        parent.children.push(node);
                    }
                    None => self.document.roots.push(node),
                }
                self.selection = Selection::single(id);
            }
            EditorCommand::AddSibling => {
                let id = self.unique_id("node");
                let mut node = UiDocumentNode::new(id.as_str())
                    .layout(UiLayout::default().size(180.0, 40.0))
                    .style(UiStyle::default().class("panel"));
                node.text = Some(UiText::new("New node"));
                match selected
                    .as_deref()
                    .and_then(|selected| locate(&self.document.roots, selected))
                {
                    Some((parent, index)) => {
                        insert_at(&mut self.document.roots, parent.as_deref(), index + 1, node)?;
                    }
                    None => self.document.roots.push(node),
                }
                self.selection = Selection::single(id);
            }
            EditorCommand::RemoveSelection => {
                if let Some(selected) = selected.as_deref()
                    && layers::remove_selected(&mut self.layers, selected)
                {
                    self.selection = Selection::none();
                    self.touch();
                    self.refresh_diagnostics();
                    return Ok(());
                }
                let Some(selected) = selected else {
                    return Err("nothing selected".to_string());
                };
                let (parent, _) = locate(&self.document.roots, &selected)
                    .ok_or_else(|| format!("unknown node '{selected}'"))?;
                take_node(&mut self.document.roots, &selected)
                    .ok_or_else(|| format!("unknown node '{selected}'"))?;
                self.selection = parent.map(Selection::single).unwrap_or_default();
            }
            EditorCommand::MoveUp | EditorCommand::MoveDown => {
                if let Some(selected) = selected.as_deref()
                    && layers::parse_layer_selection_id(selected).is_some()
                {
                    let delta = if command == EditorCommand::MoveUp {
                        -1
                    } else {
                        1
                    };
                    layers::move_selected(&mut self.layers, selected, delta);
                    self.touch();
                    self.refresh_diagnostics();
                    return Ok(());
                }
                let Some(selected) = selected else {
                    return Err("nothing selected".to_string());
                };
                let (parent, index) = locate(&self.document.roots, &selected)
                    .ok_or_else(|| format!("unknown node '{selected}'"))?;
                let target = if command == EditorCommand::MoveUp {
                    index.checked_sub(1)
                } else {
                    Some(index + 1)
                };
                let Some(target) = target else {
                    return Ok(());
                };
                let mut node = take_node(&mut self.document.roots, &selected)
                    .ok_or_else(|| format!("unknown node '{selected}'"))?;
                if command == EditorCommand::MoveDown {
                    node.id = UiId::from(node.id.as_str());
                }
                insert_at(&mut self.document.roots, parent.as_deref(), target, node)?;
            }
            EditorCommand::ReparentOut => {
                let Some(selected) = selected else {
                    return Err("nothing selected".to_string());
                };
                let (parent, _) = locate(&self.document.roots, &selected)
                    .ok_or_else(|| format!("unknown node '{selected}'"))?;
                let Some(parent) = parent else {
                    return Ok(());
                };
                let (grandparent, _) = locate(&self.document.roots, &parent)
                    .ok_or_else(|| format!("unknown node '{parent}'"))?;
                let node = take_node(&mut self.document.roots, &selected)
                    .ok_or_else(|| format!("unknown node '{selected}'"))?;
                let index = grandparent
                    .as_deref()
                    .and_then(|grandparent| child_count(&self.document.roots, grandparent));
                insert_at(
                    &mut self.document.roots,
                    grandparent.as_deref(),
                    index.unwrap_or(usize::MAX),
                    node,
                )?;
                self.selection = Selection::single(selected);
            }
            EditorCommand::DuplicateSelection => {
                if let Some(selected) = selected.as_deref()
                    && let Some(duplicate) = layers::duplicate(&mut self.layers, selected)
                {
                    self.selection = Selection::single(duplicate);
                    self.touch();
                    self.refresh_diagnostics();
                    return Ok(());
                }
                let Some(selected) = selected else {
                    return Err("nothing selected".to_string());
                };
                let source = find_node(&self.document.roots, &selected)
                    .cloned()
                    .ok_or_else(|| format!("unknown node '{selected}'"))?;
                let mut copy = source;
                let mut ids = HashSet::new();
                collect_ids(&self.document.roots, &mut ids);
                unique_copy_ids(&mut copy, &mut ids);
                let (parent, index) = locate(&self.document.roots, &selected)
                    .ok_or_else(|| format!("unknown node '{selected}'"))?;
                let new_id = copy.id.to_string();
                insert_at(&mut self.document.roots, parent.as_deref(), index + 1, copy)?;
                self.selection = Selection::single(new_id);
            }
        }
        self.touch();
        self.refresh_diagnostics();
        Ok(())
    }

    fn diagnostics(&self) -> Vec<Diagnostic> {
        self.diagnostics.clone()
    }
}

fn properties_for(node: &UiDocumentNode) -> Vec<PropertyDescriptor> {
    let mut properties = Vec::new();
    properties.push(PropertyDescriptor::new(
        "node.id",
        "ID",
        "Node",
        PropertyValue::Text(node.id.to_string()),
        PropertyKind::Text,
    ));
    properties.push(PropertyDescriptor::new(
        "style.visible",
        "Visible",
        "Node",
        PropertyValue::Bool(node.style.visible.unwrap_or(true)),
        PropertyKind::Bool,
    ));

    let position = if node.layout.position == UiPosition::Absolute {
        "Absolute"
    } else {
        "Relative"
    };
    properties.push(PropertyDescriptor::new(
        "layout.position",
        "Position",
        "Layout",
        PropertyValue::Choice(position.to_string()),
        PropertyKind::choice(["Relative", "Absolute"]),
    ));
    properties.push(PropertyDescriptor::new(
        "layout.x",
        "X",
        "Layout",
        PropertyValue::Number(dimension_value(node.layout.inset.left)),
        PropertyKind::number(),
    ));
    properties.push(PropertyDescriptor::new(
        "layout.y",
        "Y",
        "Layout",
        PropertyValue::Number(dimension_value(node.layout.inset.top)),
        PropertyKind::number(),
    ));
    properties.push(PropertyDescriptor::new(
        "layout.width",
        "Width",
        "Layout",
        PropertyValue::Number(dimension_value(node.layout.width)),
        PropertyKind::number(),
    ));
    properties.push(PropertyDescriptor::new(
        "layout.height",
        "Height",
        "Layout",
        PropertyValue::Number(dimension_value(node.layout.height)),
        PropertyKind::number(),
    ));
    properties.push(PropertyDescriptor::new(
        "layout.padding",
        "Padding",
        "Layout",
        PropertyValue::Number(length_value(node.layout.padding.left)),
        PropertyKind::bounded_number(0.0, 512.0, 1.0),
    ));
    properties.push(PropertyDescriptor::new(
        "layout.gap",
        "Gap",
        "Layout",
        PropertyValue::Number(length_value(node.layout.gap.width)),
        PropertyKind::bounded_number(0.0, 256.0, 1.0),
    ));
    properties.push(PropertyDescriptor::new(
        "layout.grow",
        "Grow",
        "Layout",
        PropertyValue::Number(node.layout.flex_grow as f64),
        PropertyKind::bounded_number(0.0, 10.0, 0.1),
    ));
    let direction = match node.layout.direction {
        ignit_ui::UiFlexDirection::Row => "Row",
        ignit_ui::UiFlexDirection::RowReverse => "RowReverse",
        ignit_ui::UiFlexDirection::Column => "Column",
        ignit_ui::UiFlexDirection::ColumnReverse => "ColumnReverse",
    };
    properties.push(PropertyDescriptor::new(
        "layout.direction",
        "Direction",
        "Layout",
        PropertyValue::Choice(direction.to_string()),
        PropertyKind::choice(["Row", "Column", "RowReverse", "ColumnReverse"]),
    ));

    let background = match &node.style.background {
        Some(UiColor::Rgba(color)) => *color,
        Some(UiColor::Token(_)) => [0.15, 0.17, 0.22, 1.0],
        None => [0.0, 0.0, 0.0, 0.0],
    };
    properties.push(PropertyDescriptor::new(
        "style.background",
        "Background",
        "Style",
        PropertyValue::Color(background),
        PropertyKind::Color,
    ));
    properties.push(PropertyDescriptor::new(
        "style.opacity",
        "Opacity",
        "Style",
        PropertyValue::Number(node.style.opacity.unwrap_or(1.0) as f64),
        PropertyKind::bounded_number(0.0, 1.0, 0.01),
    ));
    properties.push(PropertyDescriptor::new(
        "style.radius",
        "Radius",
        "Style",
        PropertyValue::Number(node.style.radius.top_left as f64),
        PropertyKind::bounded_number(0.0, 128.0, 1.0),
    ));
    properties.push(PropertyDescriptor::new(
        "style.border_width",
        "Border",
        "Style",
        PropertyValue::Number(
            node.style
                .border
                .as_ref()
                .map(|border| border.width as f64)
                .unwrap_or(0.0),
        ),
        PropertyKind::bounded_number(0.0, 32.0, 1.0),
    ));
    properties.push(PropertyDescriptor::new(
        "style.classes",
        "Classes",
        "Style",
        PropertyValue::Text(node.style.classes.join(" ")),
        PropertyKind::Text,
    ));

    let text = node
        .text
        .as_ref()
        .map(|text| text.value.clone())
        .unwrap_or_default();
    properties.push(PropertyDescriptor::new(
        "text.value",
        "Text",
        "Text",
        PropertyValue::Text(text),
        PropertyKind::Text,
    ));
    properties.push(PropertyDescriptor::new(
        "text.size",
        "Size",
        "Text",
        PropertyValue::Number(
            node.style
                .text
                .as_ref()
                .map(|text| text.size as f64)
                .unwrap_or(14.0),
        ),
        PropertyKind::bounded_number(1.0, 256.0, 1.0),
    ));
    properties.push(PropertyDescriptor::new(
        "text.weight",
        "Weight",
        "Text",
        PropertyValue::Integer(
            node.style
                .text
                .as_ref()
                .map(|text| text.weight as i64)
                .unwrap_or(400),
        ),
        PropertyKind::Integer {
            min: Some(100),
            max: Some(900),
        },
    ));
    let text_color = node
        .style
        .text
        .as_ref()
        .map(|text| match &text.color {
            UiColor::Rgba(color) => *color,
            UiColor::Token(_) => [0.92, 0.94, 1.0, 1.0],
        })
        .unwrap_or([0.92, 0.94, 1.0, 1.0]);
    properties.push(PropertyDescriptor::new(
        "text.color",
        "Text color",
        "Text",
        PropertyValue::Color(text_color),
        PropertyKind::Color,
    ));
    let wrap = match node.style.text.as_ref().map(|text| text.wrap) {
        Some(UiTextWrap::NoWrap) => "NoWrap",
        Some(UiTextWrap::Glyph) => "Glyph",
        _ => "Word",
    };
    properties.push(PropertyDescriptor::new(
        "text.wrap",
        "Wrap",
        "Text",
        PropertyValue::Choice(wrap.to_string()),
        PropertyKind::choice(["Word", "NoWrap", "Glyph"]),
    ));

    properties.push(PropertyDescriptor::new(
        "action.name",
        "Action",
        "Action",
        PropertyValue::Text(
            node.action
                .as_ref()
                .map(|action| action.name.clone())
                .unwrap_or_default(),
        ),
        PropertyKind::Text,
    ));

    let widget_kind = widget_kind(&node.widget);
    properties.push(PropertyDescriptor::new(
        "widget.kind",
        "Widget",
        "Widget",
        PropertyValue::Choice(widget_kind.to_string()),
        PropertyKind::choice(widget_kinds()),
    ));
    if let Some(widget) = &node.widget {
        for (id, label, value, kind) in widget_properties(widget) {
            properties.push(PropertyDescriptor::new(id, label, "Widget", value, kind));
        }
    }

    let texture = node
        .image
        .as_ref()
        .map(|image| image.texture.clone())
        .unwrap_or_default();
    properties.push(PropertyDescriptor::new(
        "image.texture",
        "Texture",
        "Image",
        PropertyValue::Text(texture),
        PropertyKind::Text,
    ));

    properties
}

fn widget_properties(
    widget: &UiWidgetSpec,
) -> Vec<(&'static str, &'static str, PropertyValue, PropertyKind)> {
    match widget {
        UiWidgetSpec::Button { label } => vec![(
            "widget.label",
            "Label",
            PropertyValue::Text(label.clone()),
            PropertyKind::Text,
        )],
        UiWidgetSpec::Toggle { on } | UiWidgetSpec::Checkbox { checked: on } => vec![(
            "widget.on",
            "On",
            PropertyValue::Bool(*on),
            PropertyKind::Bool,
        )],
        UiWidgetSpec::Slider { value, min, max } => vec![
            (
                "widget.value",
                "Value",
                PropertyValue::Number(*value as f64),
                PropertyKind::number(),
            ),
            (
                "widget.min",
                "Min",
                PropertyValue::Number(*min as f64),
                PropertyKind::number(),
            ),
            (
                "widget.max",
                "Max",
                PropertyValue::Number(*max as f64),
                PropertyKind::number(),
            ),
        ],
        UiWidgetSpec::TextBox {
            value,
            placeholder,
            multiline,
            numeric,
            ..
        } => vec![
            (
                "widget.value",
                "Value",
                PropertyValue::Text(value.clone()),
                PropertyKind::Text,
            ),
            (
                "widget.placeholder",
                "Placeholder",
                PropertyValue::Text(placeholder.clone()),
                PropertyKind::Text,
            ),
            (
                "widget.multiline",
                "Multiline",
                PropertyValue::Bool(*multiline),
                PropertyKind::Bool,
            ),
            (
                "widget.numeric",
                "Numeric",
                PropertyValue::Bool(*numeric),
                PropertyKind::Bool,
            ),
        ],
        UiWidgetSpec::ProgressBar { value } => vec![(
            "widget.value",
            "Value",
            PropertyValue::Number(*value as f64),
            PropertyKind::bounded_number(0.0, 1.0, 0.01),
        )],
        UiWidgetSpec::Dropdown {
            options,
            selected,
            open,
        } => vec![
            (
                "widget.options",
                "Options",
                PropertyValue::Text(options.join(" | ")),
                PropertyKind::Text,
            ),
            (
                "widget.selected",
                "Selected",
                PropertyValue::Integer(*selected as i64),
                PropertyKind::Integer {
                    min: Some(0),
                    max: None,
                },
            ),
            (
                "widget.open",
                "Open",
                PropertyValue::Bool(*open),
                PropertyKind::Bool,
            ),
        ],
        UiWidgetSpec::ListBox { items, selected } => vec![
            (
                "widget.options",
                "Items",
                PropertyValue::Text(items.join(" | ")),
                PropertyKind::Text,
            ),
            (
                "widget.selected",
                "Selected",
                PropertyValue::Integer(*selected as i64),
                PropertyKind::Integer {
                    min: Some(0),
                    max: None,
                },
            ),
        ],
        UiWidgetSpec::RadioGroup {
            options, selected, ..
        } => vec![
            (
                "widget.options",
                "Options",
                PropertyValue::Text(options.join(" | ")),
                PropertyKind::Text,
            ),
            (
                "widget.selected",
                "Selected",
                PropertyValue::Integer(*selected as i64),
                PropertyKind::Integer {
                    min: Some(0),
                    max: None,
                },
            ),
        ],
        UiWidgetSpec::Tabs { tabs, active, .. } => vec![
            (
                "widget.options",
                "Tabs",
                PropertyValue::Text(tabs.join(" | ")),
                PropertyKind::Text,
            ),
            (
                "widget.selected",
                "Active",
                PropertyValue::Integer(*active as i64),
                PropertyKind::Integer {
                    min: Some(0),
                    max: None,
                },
            ),
        ],
        UiWidgetSpec::Collapsible { open, .. } => vec![(
            "widget.open",
            "Open",
            PropertyValue::Bool(*open),
            PropertyKind::Bool,
        )],
        UiWidgetSpec::FloatingWindow { title, open } => vec![
            (
                "widget.title",
                "Title",
                PropertyValue::Text(title.clone()),
                PropertyKind::Text,
            ),
            (
                "widget.open",
                "Open",
                PropertyValue::Bool(*open),
                PropertyKind::Bool,
            ),
        ],
        UiWidgetSpec::Sparkline { max, .. } | UiWidgetSpec::Graph { max, .. } => vec![(
            "widget.max",
            "Max",
            PropertyValue::Number(*max as f64),
            PropertyKind::number(),
        )],
        _ => Vec::new(),
    }
}

fn widget_kind(widget: &Option<UiWidgetSpec>) -> &'static str {
    match widget {
        None | Some(UiWidgetSpec::None) => "None",
        Some(UiWidgetSpec::Button { .. }) => "Button",
        Some(UiWidgetSpec::Toggle { .. }) => "Toggle",
        Some(UiWidgetSpec::Checkbox { .. }) => "Checkbox",
        Some(UiWidgetSpec::Slider { .. }) => "Slider",
        Some(UiWidgetSpec::TextBox { .. }) => "TextBox",
        Some(UiWidgetSpec::ProgressBar { .. }) => "ProgressBar",
        Some(UiWidgetSpec::Dropdown { .. }) => "Dropdown",
        Some(UiWidgetSpec::ListBox { .. }) => "ListBox",
        Some(UiWidgetSpec::RadioGroup { .. }) => "RadioGroup",
        Some(UiWidgetSpec::Tabs { .. }) => "Tabs",
        Some(UiWidgetSpec::Collapsible { .. }) => "Collapsible",
        Some(UiWidgetSpec::FloatingWindow { .. }) => "FloatingWindow",
        Some(UiWidgetSpec::Sparkline { .. }) => "Sparkline",
        Some(UiWidgetSpec::Graph { .. }) => "Graph",
        Some(UiWidgetSpec::Waveform { .. }) => "Waveform",
        Some(UiWidgetSpec::Heatmap { .. }) => "Heatmap",
        Some(UiWidgetSpec::Tooltip { .. }) => "Tooltip",
        Some(UiWidgetSpec::Popup { .. }) => "Popup",
        Some(UiWidgetSpec::Menu { .. }) => "Menu",
        Some(UiWidgetSpec::Modal { .. }) => "Modal",
        Some(UiWidgetSpec::Divider) => "Divider",
    }
}

fn widget_kinds() -> Vec<&'static str> {
    vec![
        "None",
        "Button",
        "Toggle",
        "Checkbox",
        "Slider",
        "TextBox",
        "ProgressBar",
        "Dropdown",
        "ListBox",
        "RadioGroup",
        "Tabs",
        "Collapsible",
        "FloatingWindow",
        "Divider",
    ]
}

fn widget_label(widget: &UiWidgetSpec) -> Option<String> {
    match widget {
        UiWidgetSpec::Button { label } => Some(label.clone()),
        UiWidgetSpec::FloatingWindow { title, .. } => Some(title.clone()),
        UiWidgetSpec::TextBox { value, .. } => Some(value.clone()),
        _ => None,
    }
}

fn dimension_value(value: UiDimension) -> f64 {
    match value {
        UiDimension::Auto => 0.0,
        UiDimension::Length(value) | UiDimension::Percent(value) => value as f64,
    }
}

fn length_value(value: UiLengthPercentage) -> f64 {
    match value {
        UiLengthPercentage::Zero => 0.0,
        UiLengthPercentage::Length(value) | UiLengthPercentage::Percent(value) => value as f64,
    }
}

fn flatten_outliner(
    node: &UiDocumentNode,
    depth: usize,
    ancestors_last: &[bool],
    is_last: bool,
    out: &mut Vec<OutlinerItem>,
) {
    let label = node
        .text
        .as_ref()
        .map(|text| text.value.trim())
        .filter(|text| !text.is_empty())
        .map(|text| format!("{} · {text}", node.id))
        .unwrap_or_else(|| node.id.to_string());
    let mut item = OutlinerItem::new(node.id.to_string(), label, depth);
    item.has_children = !node.children.is_empty();
    item.is_last = is_last;
    item.ancestors_last = ancestors_last.to_vec();
    out.push(item);

    let mut child_ancestors = ancestors_last.to_vec();
    child_ancestors.push(is_last);
    for (index, child) in node.children.iter().enumerate() {
        flatten_outliner(
            child,
            depth + 1,
            &child_ancestors,
            index + 1 == node.children.len(),
            out,
        );
    }
}

fn find_node<'a>(nodes: &'a [UiDocumentNode], id: &str) -> Option<&'a UiDocumentNode> {
    for node in nodes {
        if node.id.as_str() == id {
            return Some(node);
        }
        if let Some(found) = find_node(&node.children, id) {
            return Some(found);
        }
    }
    None
}

fn find_node_mut<'a>(nodes: &'a mut [UiDocumentNode], id: &str) -> Option<&'a mut UiDocumentNode> {
    for node in nodes {
        if node.id.as_str() == id {
            return Some(node);
        }
        if let Some(found) = find_node_mut(&mut node.children, id) {
            return Some(found);
        }
    }
    None
}

fn collect_ids(nodes: &[UiDocumentNode], ids: &mut HashSet<String>) {
    for node in nodes {
        ids.insert(node.id.to_string());
        collect_ids(&node.children, ids);
    }
}

fn unique_copy_ids(node: &mut UiDocumentNode, ids: &mut HashSet<String>) {
    let base = format!("{}_copy", node.id);
    let id = unique_from(ids, &base);
    node.id = UiId::from(id.clone());
    ids.insert(id);
    for child in &mut node.children {
        unique_copy_ids(child, ids);
    }
}

fn unique_from(ids: &HashSet<String>, base: &str) -> String {
    if !ids.contains(base) {
        return base.to_string();
    }
    for index in 2.. {
        let candidate = format!("{base}_{index}");
        if !ids.contains(&candidate) {
            return candidate;
        }
    }
    unreachable!()
}

/// Finds a node's parent ID and sibling index.
fn locate(nodes: &[UiDocumentNode], id: &str) -> Option<(Option<String>, usize)> {
    for (index, node) in nodes.iter().enumerate() {
        if node.id.as_str() == id {
            return Some((None, index));
        }
        if let Some((parent, child_index)) = locate(&node.children, id) {
            return Some((parent.or_else(|| Some(node.id.to_string())), child_index));
        }
    }
    None
}

fn take_node(nodes: &mut Vec<UiDocumentNode>, id: &str) -> Option<UiDocumentNode> {
    for index in 0..nodes.len() {
        if nodes[index].id.as_str() == id {
            return Some(nodes.remove(index));
        }
        if let Some(node) = take_node(&mut nodes[index].children, id) {
            return Some(node);
        }
    }
    None
}

fn child_count(nodes: &[UiDocumentNode], parent: &str) -> Option<usize> {
    find_node(nodes, parent).map(|node| node.children.len())
}

fn insert_at(
    nodes: &mut Vec<UiDocumentNode>,
    parent: Option<&str>,
    index: usize,
    node: UiDocumentNode,
) -> Result<(), String> {
    match parent {
        None => {
            let index = index.min(nodes.len());
            nodes.insert(index, node);
        }
        Some(parent) => {
            let parent_node =
                find_node_mut(nodes, parent).ok_or_else(|| format!("unknown parent '{parent}'"))?;
            let index = index.min(parent_node.children.len());
            parent_node.children.insert(index, node);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ignit_ui::UiDocumentNode;

    fn document() -> UiEditorDocument {
        let mut root = UiDocumentNode::new("root")
            .layout(UiLayout::column().size(800.0, 600.0))
            .style(UiStyle::default().background(UiColor::token("bg")));
        root.children.push(
            UiDocumentNode::new("title")
                .layout(UiLayout::default().size(200.0, 32.0))
                .text("Hello"),
        );
        root.children.push(
            UiDocumentNode::new("button")
                .layout(UiLayout::default().size(140.0, 36.0))
                .widget(UiWidgetSpec::Button {
                    label: "Apply".into(),
                }),
        );
        UiEditorDocument::new(UiDocument {
            version: UI_DOCUMENT_VERSION,
            roots: vec![root],
        })
    }

    #[test]
    fn outliner_flattens_the_document() {
        let document = document();
        let rows = document.outliner();
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].id, "root");
        assert_eq!(rows[1].depth, 1);
        assert_eq!(rows[1].id, "title");
    }

    #[test]
    fn selection_exposes_properties_for_the_selected_node() {
        let mut document = document();
        document.set_selection(Selection::single("button"));
        let properties = document.properties();
        assert!(
            properties
                .iter()
                .any(|property| property.id == "layout.width")
        );
        assert!(
            properties
                .iter()
                .any(|property| property.id == "widget.label")
        );
        let label = properties
            .iter()
            .find(|property| property.id == "widget.label")
            .unwrap();
        assert_eq!(label.value, PropertyValue::Text("Apply".into()));
    }

    #[test]
    fn dragging_a_relative_node_keeps_its_layout_position_mode() {
        let mut document = document();
        let id = document.document().roots[0].id.as_str().to_string();
        document.set_selection(ignit_editor::Selection::single(id));
        document
            .set_property("layout.x", PropertyValue::Number(12.0))
            .unwrap();
        document
            .set_property("layout.y", PropertyValue::Number(8.0))
            .unwrap();
        let node = document.selected_node().unwrap();
        assert_eq!(node.layout.position, ignit_ui::UiPosition::Relative);
        assert_eq!(node.layout.inset.left, UiDimension::Length(12.0));
        assert_eq!(node.layout.inset.top, UiDimension::Length(8.0));
    }

    #[test]
    fn layout_and_style_properties_edit_the_document() {
        let mut document = document();
        document.set_selection(Selection::single("title"));
        document
            .set_property("layout.width", PropertyValue::Number(320.0))
            .unwrap();
        document
            .set_property("text.value", PropertyValue::Text("Changed".into()))
            .unwrap();
        let title = document.selected_node().unwrap();
        assert_eq!(title.layout.width, UiDimension::Length(320.0));
        assert_eq!(title.text.as_ref().unwrap().value, "Changed");
        assert!(document.is_dirty());
    }

    #[test]
    fn widget_kind_switches_the_widget_and_fields() {
        let mut document = document();
        document.set_selection(Selection::single("button"));
        document
            .set_property("widget.kind", PropertyValue::Choice("Slider".into()))
            .unwrap();
        assert!(matches!(
            document.selected_node().unwrap().widget,
            Some(UiWidgetSpec::Slider { .. })
        ));
        document
            .set_property("widget.value", PropertyValue::Number(0.8))
            .unwrap();
        match document.selected_node().unwrap().widget.as_ref().unwrap() {
            UiWidgetSpec::Slider { value, .. } => assert!((value - 0.8).abs() < f32::EPSILON),
            _ => panic!("slider expected"),
        }
    }

    #[test]
    fn add_remove_and_duplicate_commands_change_the_tree() {
        let mut document = document();
        document.set_selection(Selection::single("root"));
        document.command(EditorCommand::AddItem).unwrap();
        assert_eq!(document.outliner().len(), 4);
        document.command(EditorCommand::DuplicateSelection).unwrap();
        assert_eq!(document.outliner().len(), 5);
        document.command(EditorCommand::RemoveSelection).unwrap();
        assert_eq!(document.outliner().len(), 4);
    }

    #[test]
    fn duplicate_renames_the_whole_subtree() {
        let mut document = document();
        document.set_selection(Selection::single("root"));
        document.command(EditorCommand::DuplicateSelection).unwrap();
        let document = document.document();
        assert_eq!(document.roots.len(), 2);
        assert_eq!(document.roots[1].id.as_str(), "root_copy");
        assert_eq!(document.roots[1].children[0].id.as_str(), "title_copy");
        assert_eq!(document.roots[1].children[1].id.as_str(), "button_copy");
    }

    #[test]
    fn move_down_reorders_siblings() {
        let mut document = document();
        document.set_selection(Selection::single("title"));
        document.command(EditorCommand::MoveDown).unwrap();
        let root = &document.document().roots[0];
        assert_eq!(root.children[0].id.as_str(), "button");
        assert_eq!(root.children[1].id.as_str(), "title");
    }

    #[test]
    fn rename_rejects_duplicate_ids() {
        let mut document = document();
        document.set_selection(Selection::single("title"));
        assert!(
            document
                .set_property("node.id", PropertyValue::Text("button".into()))
                .is_err()
        );
        document
            .set_property("node.id", PropertyValue::Text("headline".into()))
            .unwrap();
        assert_eq!(document.selection().primary(), Some("headline"));
    }

    #[test]
    fn snapshots_restore_the_whole_document() {
        let mut document = document();
        let snapshot = document.snapshot();
        document.set_selection(Selection::single("title"));
        document
            .set_property("text.value", PropertyValue::Text("Other".into()))
            .unwrap();
        assert!(document.is_dirty());
        document.restore(snapshot).unwrap();
        assert_eq!(
            find_node(&document.document().roots, "title")
                .unwrap()
                .text
                .as_ref()
                .unwrap()
                .value,
            "Hello"
        );
        assert!(!document.is_dirty());
    }

    #[test]
    fn ron_round_trip_preserves_the_document() {
        let document = document();
        let source = document.to_ron().unwrap();
        let parsed = UiEditorDocument::from_ron(&source).unwrap();
        assert_eq!(parsed.outliner(), document.outliner());
    }

    #[test]
    fn save_to_writes_a_loadable_canonical_document() {
        let directory = std::env::temp_dir().join(format!(
            "ignit-ui-editor-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let path = directory.join("screen.ui.ron");
        let mut document = document();
        document.save_to(path.to_str().unwrap()).unwrap();
        assert!(path.exists());
        let loaded = UiEditorDocument::load(&path).unwrap();
        assert_eq!(loaded.outliner(), document.outliner());
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn save_to_dispatches_by_extension() {
        let directory = std::env::temp_dir().join(format!(
            "ignit-ui-editor-formats-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let baseline = serde_json::to_value(document().document()).unwrap();
        for format in DocumentFormat::ALL {
            let path = directory.join(format!("screen.ui.{}", format.extension()));
            let mut document = document();
            document.save_to(path.to_str().unwrap()).unwrap();
            let loaded = UiEditorDocument::load(&path).unwrap();
            assert_eq!(
                serde_json::to_value(loaded.document()).unwrap(),
                baseline,
                "{}",
                format.name()
            );
        }
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn ui_layers_round_trip_and_edit_through_the_outliner() {
        let mut document = document();
        let selection = document.add_layer("Scenes/Extra.ron").unwrap();
        assert_eq!(selection, "__scene_layer:extra");
        let rows = document.outliner();
        assert_eq!(rows.last().unwrap().id, "__scene_layer:extra");
        document
            .set_property("layer.label", PropertyValue::Text("Extra".into()))
            .unwrap();
        document
            .set_property("layer.visible", PropertyValue::Bool(false))
            .unwrap();
        assert_eq!(document.layers()[0].label.as_deref(), Some("Extra"));
        document.command(EditorCommand::DuplicateSelection).unwrap();
        assert_eq!(
            document.selection().primary(),
            Some("__scene_layer:extra_copy")
        );
        document.command(EditorCommand::MoveUp).unwrap();
        assert_eq!(document.layers()[0].id, "extra_copy");
        document.command(EditorCommand::RemoveSelection).unwrap();

        let source = document.to_ron().unwrap();
        let parsed = SceneDocument::from_ron(&source).unwrap();
        assert_eq!(parsed.kind(), SceneKind::Ui);
        assert_eq!(parsed.layers.len(), 1);
        assert_eq!(parsed.layers[0].id, "extra");
        let reloaded = UiEditorDocument::from_ron(&source).unwrap();
        assert_eq!(reloaded.layers().len(), 1);
    }
}
