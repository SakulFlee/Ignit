//! Style, theme tokens, classes, and resolved paint/text state.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use ignit_serialization::DocumentFormat;

use crate::geometry::UiPoint;

/// Linear or sRGB RGBA colour components.
pub type UiRgba = [f32; 4];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
/// A colour value or theme colour-token name.
pub enum UiColor {
    /// Direct linear/sRGB RGBA colour.
    Rgba(UiRgba),
    /// Reference to a theme colour token.
    Token(String),
}

impl Default for UiColor {
    fn default() -> Self {
        Self::Rgba([0.0, 0.0, 0.0, 0.0])
    }
}

impl UiColor {
    /// Creates a direct RGBA colour.
    pub fn rgba(color: UiRgba) -> Self {
        Self::Rgba(color)
    }

    /// Creates a colour referencing a theme token.
    pub fn token(name: impl Into<String>) -> Self {
        Self::Token(name.into())
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
/// Four independent rounded-corner radii.
pub struct UiCorners {
    /// Top-left corner radius.
    pub top_left: f32,
    /// Top-right corner radius.
    pub top_right: f32,
    /// Bottom-right corner radius.
    pub bottom_right: f32,
    /// Bottom-left corner radius.
    pub bottom_left: f32,
}

impl UiCorners {
    /// Sets all four corner radii.
    pub const fn all(radius: f32) -> Self {
        Self {
            top_left: radius,
            top_right: radius,
            bottom_right: radius,
            bottom_left: radius,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
/// Border width and colour description.
pub struct UiBorder {
    /// Border width in logical pixels.
    pub width: f32,
    /// Border colour.
    pub color: UiColor,
}

impl Default for UiBorder {
    fn default() -> Self {
        Self {
            width: 1.0,
            color: UiColor::rgba([1.0, 1.0, 1.0, 0.2]),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
/// Drop-shadow description.
pub struct UiShadow {
    /// Shadow colour.
    pub color: UiColor,
    /// Shadow offset from the rectangle.
    pub offset: UiPoint,
    /// Blur radius in logical pixels.
    pub blur: f32,
    /// Spread radius in logical pixels.
    pub spread: f32,
}

impl Default for UiShadow {
    fn default() -> Self {
        Self {
            color: UiColor::rgba([0.0, 0.0, 0.0, 0.35]),
            offset: UiPoint::new(0.0, 4.0),
            blur: 12.0,
            spread: 0.0,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
/// Text wrapping mode.
pub enum UiTextWrap {
    /// Do not wrap text.
    NoWrap,
    #[default]
    /// Wrap at word boundaries.
    Word,
    /// Wrap at any glyph boundary.
    Glyph,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
/// Horizontal or vertical alignment for a node's own text content.
pub enum UiTextAlign {
    /// Derive alignment from the node's flex layout. For leaves, a column
    /// layout maps `align_items` horizontally and `justify_content`
    /// vertically; a row layout maps them the other way around.
    #[default]
    Auto,
    /// Align to the start edge.
    Start,
    /// Center within the content box.
    Center,
    /// Align to the end edge.
    End,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
/// Typography description for a node or theme token.
pub struct UiTextStyle {
    /// Font size in logical pixels.
    pub size: f32,
    /// Optional explicit line height.
    pub line_height: Option<f32>,
    /// Text colour.
    pub color: UiColor,
    /// Optional font family name.
    pub family: Option<String>,
    /// Font weight (for example 400 or 600).
    pub weight: u16,
    /// Text wrapping mode.
    pub wrap: UiTextWrap,
    /// Whether overflowing text is shortened with an ellipsis.
    pub ellipsis: bool,
    /// Whether each line's glyph ink bounds are vertically centered in its
    /// line box. Use this for single-glyph icon labels, whose font designs can
    /// otherwise sit at different heights relative to the baseline.
    #[serde(default)]
    pub center_glyphs: bool,
    /// Horizontal alignment within the node's content box. `Auto` inherits
    /// from the node's flex layout.
    #[serde(default)]
    pub align: UiTextAlign,
    /// Vertical alignment within the node's content box. `Auto` inherits from
    /// the node's flex layout (with single-line text inputs defaulting to
    /// centered like their native widget behavior).
    #[serde(default)]
    pub vertical_align: UiTextAlign,
}

impl Default for UiTextStyle {
    fn default() -> Self {
        Self {
            size: 14.0,
            line_height: None,
            color: UiColor::token("text"),
            family: None,
            weight: 400,
            wrap: UiTextWrap::Word,
            ellipsis: false,
            center_glyphs: false,
            align: UiTextAlign::Auto,
            vertical_align: UiTextAlign::Auto,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
/// Image paint description.
pub struct UiImageStyle {
    /// Image tint colour.
    pub tint: UiColor,
    /// UV rectangle `[u0, v0, u1, v1]`.
    pub uv: [f32; 4],
    /// Optional nine-slice margins `[left, right, top, bottom]`.
    pub nine_slice: Option<[f32; 4]>,
}

impl Default for UiImageStyle {
    fn default() -> Self {
        Self {
            tint: UiColor::rgba([1.0, 1.0, 1.0, 1.0]),
            uv: [0.0, 0.0, 1.0, 1.0],
            nine_slice: None,
        }
    }
}

/// Raw RGBA8 pixels for a UI image whose texture is supplied in memory.
///
/// Used by `ignit_ui_render` for `UiImage` and dropdown thumbnail keys prefixed
/// with `embed:`; the pixels are uploaded directly without reading an asset
/// file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UiEmbeddedTexture {
    /// Image width in pixels.
    pub width: u32,
    /// Image height in pixels.
    pub height: u32,
    /// Tightly packed RGBA8 pixels, `width * height * 4` bytes.
    pub pixels: Vec<u8>,
}

/// In-memory texture table addressed by `embed:` UI image keys.
#[derive(Clone, Debug, Default)]
pub struct UiEmbeddedTextures(pub HashMap<String, UiEmbeddedTexture>);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
/// Cursor icon requested when the pointer is over a node.
pub enum UiCursorIcon {
    #[default]
    /// Platform default cursor.
    Default,
    /// Hand/pointer cursor.
    Pointer,
    /// Text/I-beam cursor.
    Text,
    /// Horizontal resize cursor.
    ResizeHorizontal,
    /// Vertical resize cursor.
    ResizeVertical,
    /// Resize the top edge of a floating window.
    ResizeNorth,
    /// Resize the bottom edge of a floating window.
    ResizeSouth,
    /// Resize the right edge of a floating window.
    ResizeEast,
    /// Resize the left edge of a floating window.
    ResizeWest,
    /// Resize the top-left or bottom-right corner of a floating window.
    ResizeNwSe,
    /// Resize the top-right or bottom-left corner of a floating window.
    ResizeNeSw,
    /// Open-hand grab cursor.
    Grab,
    /// Closed-hand grabbing cursor.
    Grabbing,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
/// Inline style values for a UI node.
pub struct UiStyle {
    /// Optional background fill.
    pub background: Option<UiColor>,
    /// Optional border.
    pub border: Option<UiBorder>,
    /// Corner radii.
    pub radius: UiCorners,
    /// Optional drop shadow.
    pub shadow: Option<UiShadow>,
    /// Optional default text style.
    pub text: Option<UiTextStyle>,
    /// Optional image paint style.
    pub image: Option<UiImageStyle>,
    /// Optional opacity multiplier.
    pub opacity: Option<f32>,
    /// Optional visibility override.
    pub visible: Option<bool>,
    /// Optional cursor icon.
    pub cursor: Option<UiCursorIcon>,
    /// Style class names referenced by this node.
    pub classes: Vec<String>,
}

impl UiStyle {
    /// Sets the background fill.
    pub fn background(mut self, color: UiColor) -> Self {
        self.background = Some(color);
        self
    }

    /// Sets all corner radii.
    pub fn radius(mut self, radius: f32) -> Self {
        self.radius = UiCorners::all(radius);
        self
    }

    /// Sets the default text style.
    pub fn padding_text(mut self, style: UiTextStyle) -> Self {
        self.text = Some(style);
        self
    }

    /// Sets visibility.
    pub fn visible(mut self, visible: bool) -> Self {
        self.visible = Some(visible);
        self
    }

    /// Sets the image paint style.
    pub fn image(mut self, image: UiImageStyle) -> Self {
        self.image = Some(image);
        self
    }

    /// Sets the border.
    pub fn border(mut self, border: UiBorder) -> Self {
        self.border = Some(border);
        self
    }

    /// Sets the opacity multiplier.
    pub fn opacity(mut self, opacity: f32) -> Self {
        self.opacity = Some(opacity);
        self
    }

    /// Adds a style class name.
    pub fn class(mut self, class: impl Into<String>) -> Self {
        self.classes.push(class.into());
        self
    }
}

/// Partial style used by classes and state overrides.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UiStylePatch {
    /// Optional background fill patch.
    pub background: Option<UiColor>,
    /// Optional border patch.
    pub border: Option<UiBorder>,
    /// Optional corner-radius patch.
    pub radius: Option<UiCorners>,
    /// Optional shadow patch.
    pub shadow: Option<UiShadow>,
    /// Optional text style patch.
    pub text: Option<UiTextStyle>,
    /// Optional image style patch.
    pub image: Option<UiImageStyle>,
    /// Optional opacity patch.
    pub opacity: Option<f32>,
    /// Optional visibility patch.
    pub visible: Option<bool>,
    /// Optional cursor patch.
    pub cursor: Option<UiCursorIcon>,
}

impl UiStylePatch {
    /// Applies every populated field of this patch to `style`.
    pub fn apply(&self, style: &mut UiStyle) {
        if let Some(value) = &self.background {
            style.background = Some(value.clone());
        }
        if let Some(value) = &self.border {
            style.border = Some(value.clone());
        }
        if let Some(value) = self.radius {
            style.radius = value;
        }
        if let Some(value) = &self.shadow {
            style.shadow = Some(value.clone());
        }
        if let Some(value) = &self.text {
            style.text = Some(value.clone());
        }
        if let Some(value) = &self.image {
            style.image = Some(value.clone());
        }
        if let Some(value) = self.opacity {
            style.opacity = Some(value);
        }
        if let Some(value) = self.visible {
            style.visible = Some(value);
        }
        if let Some(value) = self.cursor {
            style.cursor = Some(value);
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
/// Visual interaction state used for style overrides.
pub enum UiState {
    #[default]
    /// Unhovered, unpressed, unfocused, enabled state.
    Normal,
    /// Pointer hovered over the node.
    Hovered,
    /// Node pressed by the pointer.
    Pressed,
    /// Node has keyboard focus.
    Focused,
    /// Node is disabled.
    Disabled,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
/// Per-state style overrides for a class.
pub struct UiStateStyles {
    /// Patch applied while hovered.
    pub hovered: Option<UiStylePatch>,
    /// Patch applied while pressed.
    pub pressed: Option<UiStylePatch>,
    /// Patch applied while focused.
    pub focused: Option<UiStylePatch>,
    /// Patch applied while disabled.
    pub disabled: Option<UiStylePatch>,
}

impl UiStateStyles {
    /// Returns the patch for `state`, if one is defined.
    pub fn patch(&self, state: UiState) -> Option<&UiStylePatch> {
        match state {
            UiState::Normal => None,
            UiState::Hovered => self.hovered.as_ref(),
            UiState::Pressed => self.pressed.as_ref(),
            UiState::Focused => self.focused.as_ref(),
            UiState::Disabled => self.disabled.as_ref(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
/// Named style class with base style and state overrides.
pub struct UiStyleClass {
    /// Base patch applied when the class is present.
    pub style: UiStylePatch,
    /// State-specific overrides.
    pub states: UiStateStyles,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
/// Resolved border with concrete RGBA colour.
pub struct UiResolvedBorder {
    /// Border width in logical pixels.
    pub width: f32,
    /// Resolved border colour.
    pub color: UiRgba,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
/// Resolved shadow with concrete RGBA colour.
pub struct UiResolvedShadow {
    /// Resolved shadow colour.
    pub color: UiRgba,
    /// Shadow offset.
    pub offset: UiPoint,
    /// Blur radius in logical pixels.
    pub blur: f32,
    /// Spread radius in logical pixels.
    pub spread: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
/// Typography after theme colour resolution.
pub struct UiResolvedTextStyle {
    /// Font size in logical pixels.
    pub size: f32,
    /// Optional explicit line height.
    pub line_height: Option<f32>,
    /// Resolved RGBA text colour.
    pub color: UiRgba,
    /// Optional font family name.
    pub family: Option<String>,
    /// Font weight.
    pub weight: u16,
    /// Text wrapping mode.
    pub wrap: UiTextWrap,
    /// Whether overflowing text uses an ellipsis.
    pub ellipsis: bool,
    /// Whether each line's glyph ink bounds are vertically centered in its
    /// line box.
    #[serde(default)]
    pub center_glyphs: bool,
    /// Horizontal alignment within the node's content box.
    #[serde(default)]
    pub align: UiTextAlign,
    /// Vertical alignment within the node's content box.
    #[serde(default)]
    pub vertical_align: UiTextAlign,
}

impl From<&UiTextStyle> for UiResolvedTextStyle {
    fn from(value: &UiTextStyle) -> Self {
        Self {
            size: value.size,
            line_height: value.line_height,
            color: [0.0; 4],
            family: value.family.clone(),
            weight: value.weight,
            wrap: value.wrap,
            ellipsis: value.ellipsis,
            center_glyphs: value.center_glyphs,
            align: value.align,
            vertical_align: value.vertical_align,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
/// Resolved image paint values.
pub struct UiResolvedImage {
    /// Resolved RGBA tint.
    pub tint: UiRgba,
    /// UV rectangle.
    pub uv: [f32; 4],
    /// Optional nine-slice margins.
    pub nine_slice: Option<[f32; 4]>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
/// Fully resolved paint style for one node.
pub struct UiResolvedStyle {
    /// Resolved background colour.
    pub background: Option<UiRgba>,
    /// Resolved border.
    pub border: Option<UiResolvedBorder>,
    /// Corner radii.
    pub radius: UiCorners,
    /// Resolved shadow.
    pub shadow: Option<UiResolvedShadow>,
    /// Resolved text style.
    pub text: Option<UiResolvedTextStyle>,
    /// Resolved image style.
    pub image: Option<UiResolvedImage>,
    /// Effective opacity.
    pub opacity: f32,
    /// Effective visibility.
    pub visible: bool,
    /// Effective cursor icon.
    pub cursor: UiCursorIcon,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
/// Text content component for a UI node.
pub struct UiText {
    /// Text value.
    pub value: String,
}

impl UiText {
    /// Creates a text component from any string-like value.
    pub fn new(value: impl Into<String>) -> Self {
        Self {
            value: value.into(),
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
/// Image source component for a UI node.
pub struct UiImage {
    /// Texture asset key.
    pub texture: String,
}

impl UiImage {
    /// Creates an image component from a texture key.
    pub fn new(texture: impl Into<String>) -> Self {
        Self {
            texture: texture.into(),
        }
    }
}

/// Token-based theme plus style classes.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct UiTheme {
    /// Theme name used for selection and persistence.
    pub name: String,
    /// General theme revision counter.
    pub revision: u64,
    /// Layout-affecting revision counter.
    pub layout_revision: u64,
    /// Paint-only revision counter.
    pub paint_revision: u64,
    /// Named colour tokens.
    pub colors: HashMap<String, UiRgba>,
    /// Named typography tokens.
    pub typography: HashMap<String, UiTextStyle>,
    /// Named spacing tokens.
    pub spacing: HashMap<String, f32>,
    /// Named corner-radius tokens.
    pub radii: HashMap<String, f32>,
    /// Named border tokens.
    pub borders: HashMap<String, UiBorder>,
    /// Named shadow tokens.
    pub shadows: HashMap<String, UiShadow>,
    /// Named motion-duration tokens.
    pub motion: HashMap<String, f32>,
    /// Named style classes.
    pub classes: HashMap<String, UiStyleClass>,
}

impl Default for UiTheme {
    fn default() -> Self {
        Self::dark()
    }
}

impl UiTheme {
    /// Creates the built-in dark theme.
    pub fn dark() -> Self {
        let mut colors = HashMap::new();
        colors.insert("bg".into(), [0.045, 0.052, 0.075, 1.0]);
        colors.insert("surface".into(), [0.085, 0.10, 0.14, 1.0]);
        colors.insert("surface_alt".into(), [0.11, 0.13, 0.18, 1.0]);
        colors.insert("border".into(), [0.22, 0.25, 0.33, 1.0]);
        colors.insert("text".into(), [0.92, 0.94, 1.0, 1.0]);
        colors.insert("text_muted".into(), [0.60, 0.64, 0.74, 1.0]);
        colors.insert("accent".into(), [0.26, 0.62, 0.92, 1.0]);
        colors.insert("accent_hover".into(), [0.34, 0.70, 0.98, 1.0]);
        colors.insert("on_accent".into(), [0.04, 0.05, 0.07, 1.0]);
        colors.insert("info".into(), [0.26, 0.62, 0.92, 1.0]);
        colors.insert("success".into(), [0.30, 0.70, 0.50, 1.0]);
        colors.insert("warning".into(), [0.92, 0.70, 0.22, 1.0]);
        colors.insert("danger".into(), [0.92, 0.32, 0.36, 1.0]);
        colors.insert("debug".into(), [0.52, 0.55, 0.64, 1.0]);

        let mut spacing = HashMap::new();
        spacing.insert("xs".into(), 4.0);
        spacing.insert("sm".into(), 8.0);
        spacing.insert("md".into(), 12.0);
        spacing.insert("lg".into(), 16.0);
        spacing.insert("xl".into(), 24.0);

        let mut radii = HashMap::new();
        radii.insert("sm".into(), 4.0);
        radii.insert("md".into(), 8.0);
        radii.insert("lg".into(), 12.0);

        let mut typography = HashMap::new();
        typography.insert(
            "body".into(),
            UiTextStyle {
                size: 16.0,
                ..Default::default()
            },
        );
        typography.insert(
            "title".into(),
            UiTextStyle {
                size: 22.0,
                weight: 600,
                ..Default::default()
            },
        );
        typography.insert(
            "caption".into(),
            UiTextStyle {
                size: 13.0,
                color: UiColor::token("text_muted"),
                ..Default::default()
            },
        );

        let mut borders = HashMap::new();
        borders.insert("default".into(), UiBorder::default());

        let mut shadows = HashMap::new();
        shadows.insert("panel".into(), UiShadow::default());

        let mut classes = HashMap::new();
        classes.insert(
            "panel".into(),
            UiStyleClass {
                style: UiStylePatch {
                    background: Some(UiColor::token("surface")),
                    border: Some(UiBorder {
                        width: 1.0,
                        color: UiColor::token("border"),
                    }),
                    radius: Some(UiCorners::all(10.0)),
                    shadow: Some(UiShadow::default()),
                    ..Default::default()
                },
                ..Default::default()
            },
        );
        classes.insert(
            "muted".into(),
            UiStyleClass {
                style: UiStylePatch {
                    text: Some(UiTextStyle {
                        color: UiColor::token("text_muted"),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
                ..Default::default()
            },
        );
        classes.insert(
            "button".into(),
            UiStyleClass {
                style: UiStylePatch {
                    background: Some(UiColor::token("surface_alt")),
                    border: Some(UiBorder {
                        width: 1.0,
                        color: UiColor::token("border"),
                    }),
                    radius: Some(UiCorners::all(6.0)),
                    cursor: Some(UiCursorIcon::Pointer),
                    ..Default::default()
                },
                states: UiStateStyles {
                    hovered: Some(UiStylePatch {
                        background: Some(UiColor::token("surface")),
                        ..Default::default()
                    }),
                    pressed: Some(UiStylePatch {
                        background: Some(UiColor::token("accent")),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
            },
        );
        classes.insert(
            "button_primary".into(),
            UiStyleClass {
                style: UiStylePatch {
                    background: Some(UiColor::token("accent")),
                    border: Some(UiBorder {
                        width: 1.0,
                        color: UiColor::token("accent"),
                    }),
                    radius: Some(UiCorners::all(6.0)),
                    cursor: Some(UiCursorIcon::Pointer),
                    ..Default::default()
                },
                states: UiStateStyles {
                    hovered: Some(UiStylePatch {
                        background: Some(UiColor::token("accent_hover")),
                        ..Default::default()
                    }),
                    pressed: Some(UiStylePatch {
                        background: Some(UiColor::token("accent_hover")),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
            },
        );
        classes.insert(
            "input".into(),
            UiStyleClass {
                style: UiStylePatch {
                    background: Some(UiColor::token("surface_alt")),
                    border: Some(UiBorder {
                        width: 1.0,
                        color: UiColor::token("border"),
                    }),
                    radius: Some(UiCorners::all(6.0)),
                    ..Default::default()
                },
                ..Default::default()
            },
        );
        classes.insert(
            "menu_bar_button".into(),
            UiStyleClass {
                style: UiStylePatch {
                    radius: Some(UiCorners::all(6.0)),
                    ..Default::default()
                },
                states: UiStateStyles {
                    hovered: Some(UiStylePatch {
                        background: Some(UiColor::token("surface_alt")),
                        ..Default::default()
                    }),
                    pressed: Some(UiStylePatch {
                        background: Some(UiColor::token("accent")),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
            },
        );
        classes.insert(
            "menu_bar_button_open".into(),
            UiStyleClass {
                style: UiStylePatch {
                    background: Some(UiColor::token("surface_alt")),
                    radius: Some(UiCorners::all(6.0)),
                    ..Default::default()
                },
                states: UiStateStyles {
                    hovered: Some(UiStylePatch {
                        background: Some(UiColor::token("accent_hover")),
                        ..Default::default()
                    }),
                    pressed: Some(UiStylePatch {
                        background: Some(UiColor::token("accent")),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
            },
        );
        classes.insert(
            "menu_item".into(),
            UiStyleClass {
                style: UiStylePatch {
                    radius: Some(UiCorners::all(5.0)),
                    ..Default::default()
                },
                states: UiStateStyles {
                    hovered: Some(UiStylePatch {
                        background: Some(UiColor::token("surface_alt")),
                        ..Default::default()
                    }),
                    pressed: Some(UiStylePatch {
                        background: Some(UiColor::token("accent")),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
            },
        );

        Self {
            name: "dark".into(),
            revision: 1,
            layout_revision: 1,
            paint_revision: 1,
            colors,
            typography,
            spacing,
            radii,
            borders,
            shadows,
            motion: HashMap::new(),
            classes,
        }
    }

    /// Creates the built-in light theme.
    pub fn light() -> Self {
        let mut theme = Self::dark();
        theme.name = "light".into();
        theme.revision += 1;
        theme.paint_revision += 1;
        theme.colors.insert("bg".into(), [0.94, 0.95, 0.98, 1.0]);
        theme.colors.insert("surface".into(), [1.0, 1.0, 1.0, 1.0]);
        theme
            .colors
            .insert("on_accent".into(), [0.04, 0.05, 0.07, 1.0]);
        theme
            .colors
            .insert("surface_alt".into(), [0.88, 0.90, 0.95, 1.0]);
        theme
            .colors
            .insert("border".into(), [0.55, 0.60, 0.70, 1.0]);
        theme.colors.insert("text".into(), [0.08, 0.10, 0.14, 1.0]);
        theme
            .colors
            .insert("text_muted".into(), [0.30, 0.35, 0.42, 1.0]);
        theme
            .colors
            .insert("accent".into(), [0.10, 0.45, 0.80, 1.0]);
        theme
            .colors
            .insert("accent_hover".into(), [0.16, 0.52, 0.88, 1.0]);
        theme.colors.insert("info".into(), [0.10, 0.45, 0.80, 1.0]);
        theme
            .colors
            .insert("success".into(), [0.12, 0.55, 0.34, 1.0]);
        theme
            .colors
            .insert("warning".into(), [0.80, 0.55, 0.05, 1.0]);
        theme
            .colors
            .insert("danger".into(), [0.78, 0.18, 0.22, 1.0]);
        theme.colors.insert("debug".into(), [0.36, 0.38, 0.44, 1.0]);
        for (name, style) in &mut theme.typography {
            style.color = if name == "caption" {
                UiColor::rgba([0.30, 0.35, 0.42, 1.0])
            } else {
                UiColor::rgba([0.08, 0.10, 0.14, 1.0])
            };
        }
        if let Some(panel) = theme.classes.get_mut("panel") {
            panel.style.shadow = Some(UiShadow {
                color: UiColor::rgba([0.15, 0.18, 0.25, 0.22]),
                ..Default::default()
            });
        }
        theme
    }

    /// Parses a theme from `source` in `format`.
    pub fn from_source(source: &str, format: DocumentFormat) -> Result<Self, String> {
        format.parse(source)
    }

    /// Serializes the theme in `format`.
    pub fn to_source(&self, format: DocumentFormat) -> Result<String, String> {
        format.serialize(self)
    }

    /// Parses a RON theme.
    pub fn from_ron(source: &str) -> Result<Self, String> {
        Self::from_source(source, DocumentFormat::Ron)
    }

    /// Serializes the theme as canonical RON.
    pub fn to_ron(&self) -> Result<String, String> {
        self.to_source(DocumentFormat::Ron)
    }

    /// Returns the colour token `name`, if defined.
    pub fn color(&self, name: &str) -> Option<UiRgba> {
        self.colors.get(name).copied()
    }

    /// Returns the spacing token `name`, if defined.
    pub fn spacing(&self, name: &str) -> Option<f32> {
        self.spacing.get(name).copied()
    }

    /// Returns the corner-radius token `name`, if defined.
    pub fn radius(&self, name: &str) -> Option<f32> {
        self.radii.get(name).copied()
    }

    /// Sets a colour token and bumps paint revisions.
    pub fn set_color(&mut self, name: impl Into<String>, color: UiRgba) {
        self.colors.insert(name.into(), color);
        self.revision += 1;
        self.paint_revision += 1;
    }

    /// Sets a spacing token and bumps layout/paint revisions.
    pub fn set_spacing(&mut self, name: impl Into<String>, value: f32) {
        self.spacing.insert(name.into(), value);
        self.revision += 1;
        self.layout_revision += 1;
        self.paint_revision += 1;
    }

    /// Sets a corner-radius token and bumps layout/paint revisions.
    pub fn set_radius(&mut self, name: impl Into<String>, value: f32) {
        self.radii.insert(name.into(), value);
        self.revision += 1;
        self.layout_revision += 1;
        self.paint_revision += 1;
    }

    /// Sets a typography token and bumps layout/paint revisions.
    pub fn set_typography(&mut self, name: impl Into<String>, style: UiTextStyle) {
        self.typography.insert(name.into(), style);
        self.revision += 1;
        self.layout_revision += 1;
        self.paint_revision += 1;
    }

    /// Sets a style class and bumps layout/paint revisions.
    pub fn set_class(&mut self, name: impl Into<String>, class: UiStyleClass) {
        self.classes.insert(name.into(), class);
        self.revision += 1;
        self.layout_revision += 1;
        self.paint_revision += 1;
    }

    /// Resolves a colour value or token, falling back to magenta for unknown tokens.
    pub fn resolve_color(&self, color: &UiColor) -> UiRgba {
        match color {
            UiColor::Rgba(color) => *color,
            UiColor::Token(name) => self.color(name).unwrap_or([1.0, 0.0, 1.0, 1.0]),
        }
    }

    /// Resolves a text style, including its colour token.
    pub fn resolve_text(&self, style: &UiTextStyle) -> UiResolvedTextStyle {
        let mut resolved = UiResolvedTextStyle::from(style);
        resolved.color = self.resolve_color(&style.color);
        resolved
    }

    /// Resolve a node's inline style, classes, state, and nearest text token.
    pub fn resolve_style(
        &self,
        style: &UiStyle,
        inherited_classes: &[String],
        state: UiState,
    ) -> UiResolvedStyle {
        let mut merged = UiStyle::default();
        let mut relevant: Vec<&UiStyleClass> = Vec::new();
        for name in inherited_classes.iter().chain(style.classes.iter()) {
            if let Some(class) = self.classes.get(name) {
                relevant.push(class);
                class.style.apply(&mut merged);
            }
        }
        // Inline node style wins over class base values; state overrides win
        // over both so hover/pressed feedback is always visible.
        UiStylePatch {
            background: style.background.clone(),
            border: style.border.clone(),
            radius: Some(style.radius),
            shadow: style.shadow.clone(),
            text: style.text.clone(),
            image: style.image.clone(),
            opacity: style.opacity,
            visible: style.visible,
            cursor: style.cursor,
        }
        .apply(&mut merged);
        for class in &relevant {
            if let Some(patch) = class.states.patch(state) {
                patch.apply(&mut merged);
            }
        }

        let text = match &merged.text {
            Some(style) => Some(self.resolve_text(style)),
            None => self
                .typography
                .get("body")
                .map(|style| self.resolve_text(style)),
        };

        UiResolvedStyle {
            background: merged
                .background
                .as_ref()
                .map(|color| self.resolve_color(color)),
            border: merged.border.as_ref().map(|border| UiResolvedBorder {
                width: border.width,
                color: self.resolve_color(&border.color),
            }),
            radius: merged.radius,
            shadow: merged.shadow.as_ref().map(|shadow| UiResolvedShadow {
                color: self.resolve_color(&shadow.color),
                offset: shadow.offset,
                blur: shadow.blur,
                spread: shadow.spread,
            }),
            text,
            image: merged.image.as_ref().map(|image| UiResolvedImage {
                tint: self.resolve_color(&image.tint),
                uv: image.uv,
                nine_slice: image.nine_slice,
            }),
            opacity: merged.opacity.unwrap_or(1.0),
            visible: merged.visible.unwrap_or(true),
            cursor: merged.cursor.unwrap_or_default(),
        }
    }

    /// Resolve a token name as a text style, falling back to body.
    pub fn text_token(&self, name: &str) -> Option<UiResolvedTextStyle> {
        self.typography
            .get(name)
            .map(|style| self.resolve_text(style))
    }
}

/// Named themes; the active theme is used unless a `UiThemeScope` selects one.
#[derive(Clone, Debug, Default)]
pub struct UiThemes {
    /// Active default theme.
    pub active: UiTheme,
    /// Additional selectable themes keyed by name.
    pub named: HashMap<String, UiTheme>,
}

impl UiThemes {
    /// Creates a theme collection with `active` and no named themes.
    pub fn with_active(active: UiTheme) -> Self {
        Self {
            active,
            named: HashMap::new(),
        }
    }

    /// Selects the named theme if present, otherwise the active theme.
    pub fn get(&self, name: Option<&str>) -> &UiTheme {
        name.and_then(|name| self.named.get(name))
            .unwrap_or(&self.active)
    }

    /// Registers a named theme using its `name` field.
    pub fn insert(&mut self, theme: UiTheme) {
        self.named.insert(theme.name.clone(), theme);
    }
}
