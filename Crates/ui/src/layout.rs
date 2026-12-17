//! Serializable layout style and the Taffy bridge.

use serde::{Deserialize, Serialize};
use taffy::prelude::*;
use taffy::style_helpers::TaffyGridLine;
use taffy::{MaxTrackSizingFunction, MinTrackSizingFunction, TrackSizingFunction};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
/// Taffy display mode.
pub enum UiDisplay {
    #[default]
    /// Flexbox layout.
    Flex,
    /// CSS grid layout.
    Grid,
    /// Block layout.
    Block,
    /// Hide the node and exclude it from layout (`display: none`).
    None,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
/// Main-axis flex direction.
pub enum UiFlexDirection {
    /// Left-to-right row.
    Row,
    #[default]
    /// Top-to-bottom column.
    Column,
    /// Right-to-left row.
    RowReverse,
    /// Bottom-to-top column.
    ColumnReverse,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
/// Flex line wrapping behavior.
pub enum UiFlexWrap {
    #[default]
    /// Keep all items on one line.
    NoWrap,
    /// Wrap items onto additional lines.
    Wrap,
    /// Wrap items with reversed cross-axis order.
    WrapReverse,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
/// Main-axis content distribution.
pub enum UiJustify {
    #[default]
    /// Pack items at the start.
    Start,
    /// Pack items at the end.
    End,
    /// Center items.
    Center,
    /// Distribute items with space between them.
    SpaceBetween,
    /// Distribute items with equal space around them.
    SpaceAround,
    /// Distribute items with equal space including edges.
    SpaceEvenly,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
/// Cross-axis alignment.
pub enum UiAlign {
    /// Align to the start.
    Start,
    /// Align to the end.
    End,
    /// Align to the flex start.
    FlexStart,
    /// Align to the flex end.
    FlexEnd,
    /// Center items.
    Center,
    /// Align item baselines.
    Baseline,
    #[default]
    /// Stretch items to fill the cross axis.
    Stretch,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
/// A constrained size value: auto, fixed length, or percentage.
pub enum UiDimension {
    #[default]
    /// Let layout determine the size.
    Auto,
    /// Fixed logical-pixel length.
    Length(f32),
    /// Percentage of the parent size.
    Percent(f32),
}

impl UiDimension {
    /// Zero length.
    pub const ZERO: Self = Self::Length(0.0);
    /// Full `100%` size.
    pub const FULL: Self = Self::Percent(100.0);

    /// Resolves the dimension against `parent`, returning `None` for auto.
    pub fn resolve(self, parent: f32) -> Option<f32> {
        match self {
            Self::Auto => None,
            Self::Length(value) => Some(value),
            Self::Percent(value) => Some(parent * value / 100.0),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
/// A non-auto length or percentage value.
pub enum UiLengthPercentage {
    #[default]
    /// Zero length.
    Zero,
    /// Fixed logical-pixel length.
    Length(f32),
    /// Percentage of the parent size.
    Percent(f32),
}

impl UiLengthPercentage {
    /// Creates a fixed-length value.
    pub const fn length(value: f32) -> Self {
        Self::Length(value)
    }

    /// Creates a percentage value.
    pub const fn percent(value: f32) -> Self {
        Self::Percent(value)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
/// Four edge values (left, right, top, bottom).
pub struct UiEdges<T> {
    /// Left edge value.
    pub left: T,
    /// Right edge value.
    pub right: T,
    /// Top edge value.
    pub top: T,
    /// Bottom edge value.
    pub bottom: T,
}

impl<T: Copy> UiEdges<T> {
    /// Sets all four edges to the same value.
    pub const fn all(value: T) -> Self {
        Self {
            left: value,
            right: value,
            top: value,
            bottom: value,
        }
    }

    /// Sets horizontal and vertical edges symmetrically.
    pub const fn symmetric(horizontal: T, vertical: T) -> Self {
        Self {
            left: horizontal,
            right: horizontal,
            top: vertical,
            bottom: vertical,
        }
    }
}

impl UiEdges<UiLengthPercentage> {
    /// Creates zero-or-fixed-length edges from one padding value.
    pub fn length(value: f32) -> Self {
        Self::all(UiLengthPercentage::Length(value))
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
/// Row and column gap between flex/grid children.
pub struct UiGap {
    /// Horizontal gap.
    pub width: UiLengthPercentage,
    /// Vertical gap.
    pub height: UiLengthPercentage,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
/// Positioning mode.
pub enum UiPosition {
    #[default]
    /// Normal flow positioning.
    Relative,
    /// Out-of-flow absolute positioning.
    Absolute,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
/// Overflow handling.
pub enum UiOverflow {
    #[default]
    /// Allow content to paint outside the box.
    Visible,
    /// Clip overflowing content.
    Hidden,
    /// Clip and allow scrolling.
    Scroll,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
/// Grid auto-placement flow.
pub enum UiGridAutoFlow {
    #[default]
    /// Fill rows first.
    Row,
    /// Fill columns first.
    Column,
    /// Row flow with dense packing.
    RowDense,
    /// Column flow with dense packing.
    ColumnDense,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
/// Grid track sizing rule.
pub enum UiTrack {
    #[default]
    /// Size to content.
    Auto,
    /// Fixed logical-pixel track size.
    Length(f32),
    /// Percentage track size.
    Percent(f32),
    /// Flexible fraction of remaining space.
    Fr(f32),
    /// Min/max range built from two track rules.
    MinMax(Box<UiTrack>, Box<UiTrack>),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
/// Placement of a grid item in one axis.
pub enum UiGridPlacement {
    #[default]
    /// Automatic placement.
    Auto,
    /// Explicit line index.
    Line(i16),
    /// Span count.
    Span(u16),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
/// Start and end grid placement for an item.
pub struct UiGridLine {
    /// Start placement.
    pub start: UiGridPlacement,
    /// End placement.
    pub end: UiGridPlacement,
}

/// Serializable layout description, bridged to [`taffy::Style`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UiLayout {
    /// Display mode.
    pub display: UiDisplay,
    /// Flex direction.
    pub direction: UiFlexDirection,
    /// Flex wrapping.
    pub wrap: UiFlexWrap,
    /// Main-axis justification.
    pub justify_content: UiJustify,
    /// Cross-axis item alignment.
    pub align_items: UiAlign,
    /// Optional per-item cross-axis alignment override.
    pub align_self: Option<UiAlign>,
    /// Width constraint.
    pub width: UiDimension,
    /// Height constraint.
    pub height: UiDimension,
    /// Minimum width constraint.
    pub min_width: UiDimension,
    /// Minimum height constraint.
    pub min_height: UiDimension,
    /// Maximum width constraint.
    pub max_width: UiDimension,
    /// Maximum height constraint.
    pub max_height: UiDimension,
    /// Padding edges.
    pub padding: UiEdges<UiLengthPercentage>,
    /// Margin edges.
    pub margin: UiEdges<UiDimension>,
    /// Row and column gap.
    pub gap: UiGap,
    /// Positioning mode.
    pub position: UiPosition,
    /// Inset offsets for positioned nodes.
    pub inset: UiEdges<UiDimension>,
    /// Flex grow factor.
    pub flex_grow: f32,
    /// Flex shrink factor.
    pub flex_shrink: f32,
    /// Flex basis size.
    pub flex_basis: UiDimension,
    /// Overflow behavior.
    pub overflow: UiOverflow,
    /// Grid column track template.
    pub grid_template_columns: Vec<UiTrack>,
    /// Grid row track template.
    pub grid_template_rows: Vec<UiTrack>,
    /// Grid auto-placement flow.
    pub grid_auto_flow: UiGridAutoFlow,
    /// Grid column placement.
    pub grid_column: UiGridLine,
    /// Grid row placement.
    pub grid_row: UiGridLine,
}

impl Default for UiLayout {
    fn default() -> Self {
        Self {
            display: UiDisplay::Flex,
            direction: UiFlexDirection::Column,
            wrap: UiFlexWrap::NoWrap,
            justify_content: UiJustify::Start,
            align_items: UiAlign::Stretch,
            align_self: None,
            width: UiDimension::Auto,
            height: UiDimension::Auto,
            min_width: UiDimension::Auto,
            min_height: UiDimension::Auto,
            max_width: UiDimension::Auto,
            max_height: UiDimension::Auto,
            padding: UiEdges::all(UiLengthPercentage::Zero),
            margin: UiEdges::all(UiDimension::Length(0.0)),
            gap: UiGap {
                width: UiLengthPercentage::Zero,
                height: UiLengthPercentage::Zero,
            },
            position: UiPosition::Relative,
            inset: UiEdges::all(UiDimension::Auto),
            flex_grow: 0.0,
            flex_shrink: 1.0,
            flex_basis: UiDimension::Auto,
            overflow: UiOverflow::Visible,
            grid_template_columns: Vec::new(),
            grid_template_rows: Vec::new(),
            grid_auto_flow: UiGridAutoFlow::Row,
            grid_column: UiGridLine::default(),
            grid_row: UiGridLine::default(),
        }
    }
}

impl UiLayout {
    /// Creates a left-to-right row layout.
    pub fn row() -> Self {
        Self {
            direction: UiFlexDirection::Row,
            ..Default::default()
        }
    }

    /// Creates a top-to-bottom column layout (the default).
    pub fn column() -> Self {
        Self::default()
    }

    /// Sets the display mode.
    pub fn display(mut self, display: UiDisplay) -> Self {
        self.display = display;
        self
    }

    /// Sets the flex direction.
    pub fn direction(mut self, direction: UiFlexDirection) -> Self {
        self.direction = direction;
        self
    }

    /// Sets main-axis justification.
    pub fn justify(mut self, justify: UiJustify) -> Self {
        self.justify_content = justify;
        self
    }

    /// Sets cross-axis alignment.
    pub fn align_items(mut self, align: UiAlign) -> Self {
        self.align_items = align;
        self
    }

    /// Sets a fixed width.
    pub fn width(mut self, width: f32) -> Self {
        self.width = UiDimension::Length(width);
        self
    }

    /// Sets a fixed height.
    pub fn height(mut self, height: f32) -> Self {
        self.height = UiDimension::Length(height);
        self
    }

    /// Sets a percentage width.
    pub fn width_percent(mut self, percent: f32) -> Self {
        self.width = UiDimension::Percent(percent);
        self
    }

    /// Sets a percentage height.
    pub fn height_percent(mut self, percent: f32) -> Self {
        self.height = UiDimension::Percent(percent);
        self
    }

    /// Stretches width to `100%`.
    pub fn width_full(self) -> Self {
        self.width_percent(100.0)
    }

    /// Stretches height to `100%`.
    pub fn height_full(self) -> Self {
        self.height_percent(100.0)
    }

    /// Sets fixed width and height.
    pub fn size(mut self, width: f32, height: f32) -> Self {
        self.width = UiDimension::Length(width);
        self.height = UiDimension::Length(height);
        self
    }

    /// Sets padding on all edges.
    pub fn padding(mut self, padding: f32) -> Self {
        self.padding = UiEdges::length(padding);
        self
    }

    /// Sets explicit padding edges.
    pub fn padding_edges(mut self, padding: UiEdges<UiLengthPercentage>) -> Self {
        self.padding = padding;
        self
    }

    /// Sets margin on all edges.
    pub fn margin(mut self, margin: f32) -> Self {
        self.margin = UiEdges::all(UiDimension::Length(margin));
        self
    }

    /// Sets both row and column gap.
    pub fn gap(mut self, gap: f32) -> Self {
        self.gap = UiGap {
            width: UiLengthPercentage::Length(gap),
            height: UiLengthPercentage::Length(gap),
        };
        self
    }

    /// Sets `flex-grow` to 1.
    pub fn grow(mut self) -> Self {
        self.flex_grow = 1.0;
        self
    }

    /// Sets the `flex-shrink` factor.
    pub fn shrink(mut self, shrink: f32) -> Self {
        self.flex_shrink = shrink;
        self
    }

    /// Sets the flex basis.
    pub fn flex_basis(mut self, basis: UiDimension) -> Self {
        self.flex_basis = basis;
        self
    }

    /// Positions the node absolutely.
    pub fn absolute(mut self) -> Self {
        self.position = UiPosition::Absolute;
        self
    }

    /// Sets inset offsets for absolute positioning.
    pub fn inset(mut self, inset: UiEdges<UiDimension>) -> Self {
        self.inset = inset;
        self
    }

    /// Sets overflow behavior.
    pub fn overflow(mut self, overflow: UiOverflow) -> Self {
        self.overflow = overflow;
        self
    }

    /// Converts the serializable layout to a Taffy style.
    pub fn to_taffy(&self) -> Style {
        Style {
            display: match self.display {
                UiDisplay::Flex => Display::Flex,
                UiDisplay::Grid => Display::Grid,
                UiDisplay::Block => Display::Block,
                UiDisplay::None => Display::None,
            },
            flex_direction: match self.direction {
                UiFlexDirection::Row => FlexDirection::Row,
                UiFlexDirection::Column => FlexDirection::Column,
                UiFlexDirection::RowReverse => FlexDirection::RowReverse,
                UiFlexDirection::ColumnReverse => FlexDirection::ColumnReverse,
            },
            flex_wrap: match self.wrap {
                UiFlexWrap::NoWrap => FlexWrap::NoWrap,
                UiFlexWrap::Wrap => FlexWrap::Wrap,
                UiFlexWrap::WrapReverse => FlexWrap::WrapReverse,
            },
            justify_content: match self.justify_content {
                UiJustify::Start => JustifyContent::START,
                UiJustify::End => JustifyContent::END,
                UiJustify::Center => JustifyContent::CENTER,
                UiJustify::SpaceBetween => JustifyContent::SPACE_BETWEEN,
                UiJustify::SpaceAround => JustifyContent::SPACE_AROUND,
                UiJustify::SpaceEvenly => JustifyContent::SPACE_EVENLY,
            },
            align_items: align_items(self.align_items),
            align_self: self.align_self.map(align_self),
            size: Size {
                width: dimension(self.width),
                height: dimension(self.height),
            },
            min_size: Size {
                width: dimension_auto(self.min_width),
                height: dimension_auto(self.min_height),
            },
            max_size: Size {
                width: dimension_auto(self.max_width),
                height: dimension_auto(self.max_height),
            },
            padding: edges(self.padding, length_percentage),
            margin: edges(self.margin, dimension_auto),
            gap: Size {
                width: length_percentage(self.gap.width),
                height: length_percentage(self.gap.height),
            },
            position: match self.position {
                UiPosition::Relative => Position::Relative,
                UiPosition::Absolute => Position::Absolute,
            },
            inset: edges(self.inset, dimension_auto),
            flex_grow: self.flex_grow,
            flex_shrink: self.flex_shrink,
            flex_basis: dimension(self.flex_basis),
            overflow: taffy::Point {
                x: overflow(self.overflow),
                y: overflow(self.overflow),
            },
            grid_template_columns: self
                .grid_template_columns
                .iter()
                .map(|track| taffy::GridTemplateComponent::Single(track_sizing(track)))
                .collect(),
            grid_template_rows: self
                .grid_template_rows
                .iter()
                .map(|track| taffy::GridTemplateComponent::Single(track_sizing(track)))
                .collect(),
            grid_auto_flow: match self.grid_auto_flow {
                UiGridAutoFlow::Row => GridAutoFlow::Row,
                UiGridAutoFlow::Column => GridAutoFlow::Column,
                UiGridAutoFlow::RowDense => GridAutoFlow::RowDense,
                UiGridAutoFlow::ColumnDense => GridAutoFlow::ColumnDense,
            },
            grid_column: grid_line(self.grid_column),
            grid_row: grid_line(self.grid_row),
            ..Default::default()
        }
    }
}

fn dimension(value: UiDimension) -> Dimension {
    match value {
        UiDimension::Auto => Dimension::auto(),
        UiDimension::Length(value) => Dimension::length(value),
        UiDimension::Percent(value) => Dimension::percent(value / 100.0),
    }
}

fn dimension_auto(value: UiDimension) -> LengthPercentageAuto {
    match value {
        UiDimension::Auto => auto(),
        UiDimension::Length(value) => length(value),
        UiDimension::Percent(value) => percent(value / 100.0),
    }
}

fn length_percentage(value: UiLengthPercentage) -> LengthPercentage {
    match value {
        UiLengthPercentage::Zero => length(0.0),
        UiLengthPercentage::Length(value) => length(value),
        UiLengthPercentage::Percent(value) => percent(value / 100.0),
    }
}

fn edges<T: Copy, U>(value: UiEdges<T>, map: impl Fn(T) -> U) -> taffy::Rect<U> {
    taffy::Rect {
        left: map(value.left),
        right: map(value.right),
        top: map(value.top),
        bottom: map(value.bottom),
    }
}

fn align_items(value: UiAlign) -> AlignItems {
    match value {
        UiAlign::Start => AlignItems::START,
        UiAlign::End => AlignItems::END,
        UiAlign::FlexStart => AlignItems::FLEX_START,
        UiAlign::FlexEnd => AlignItems::FLEX_END,
        UiAlign::Center => AlignItems::CENTER,
        UiAlign::Baseline => AlignItems::BASELINE,
        UiAlign::Stretch => AlignItems::STRETCH,
    }
}

fn align_self(value: UiAlign) -> AlignSelf {
    match value {
        UiAlign::Start => AlignSelf::START,
        UiAlign::End => AlignSelf::END,
        UiAlign::FlexStart => AlignSelf::FLEX_START,
        UiAlign::FlexEnd => AlignSelf::FLEX_END,
        UiAlign::Center => AlignSelf::CENTER,
        UiAlign::Baseline => AlignSelf::BASELINE,
        UiAlign::Stretch => AlignSelf::STRETCH,
    }
}

fn overflow(value: UiOverflow) -> taffy::Overflow {
    match value {
        UiOverflow::Visible => taffy::Overflow::Visible,
        UiOverflow::Hidden => taffy::Overflow::Hidden,
        UiOverflow::Scroll => taffy::Overflow::Scroll,
    }
}

fn track_sizing(value: &UiTrack) -> TrackSizingFunction {
    match value {
        UiTrack::Auto => TrackSizingFunction {
            min: MinTrackSizingFunction::auto(),
            max: MaxTrackSizingFunction::auto(),
        },
        UiTrack::Length(value) => TrackSizingFunction {
            min: MinTrackSizingFunction::length(*value),
            max: MaxTrackSizingFunction::length(*value),
        },
        UiTrack::Percent(value) => TrackSizingFunction {
            min: MinTrackSizingFunction::percent(*value / 100.0),
            max: MaxTrackSizingFunction::percent(*value / 100.0),
        },
        UiTrack::Fr(value) => TrackSizingFunction {
            min: MinTrackSizingFunction::auto(),
            max: MaxTrackSizingFunction::fr(*value),
        },
        UiTrack::MinMax(min, max) => TrackSizingFunction {
            min: min_track(min),
            max: max_track(max),
        },
    }
}

fn min_track(value: &UiTrack) -> MinTrackSizingFunction {
    match value {
        UiTrack::Auto | UiTrack::Fr(_) => MinTrackSizingFunction::auto(),
        UiTrack::Length(value) => MinTrackSizingFunction::length(*value),
        UiTrack::Percent(value) => MinTrackSizingFunction::percent(*value / 100.0),
        UiTrack::MinMax(min, _) => min_track(min),
    }
}

fn max_track(value: &UiTrack) -> MaxTrackSizingFunction {
    match value {
        UiTrack::Auto => MaxTrackSizingFunction::auto(),
        UiTrack::Length(value) => MaxTrackSizingFunction::length(*value),
        UiTrack::Percent(value) => MaxTrackSizingFunction::percent(*value / 100.0),
        UiTrack::Fr(value) => MaxTrackSizingFunction::fr(*value),
        UiTrack::MinMax(_, max) => max_track(max),
    }
}

fn grid_line(value: UiGridLine) -> Line<taffy::GridPlacement> {
    Line {
        start: grid_placement(value.start),
        end: grid_placement(value.end),
    }
}

fn grid_placement(value: UiGridPlacement) -> taffy::GridPlacement {
    match value {
        UiGridPlacement::Auto => taffy::GridPlacement::Auto,
        UiGridPlacement::Line(line) => taffy::GridPlacement::from_line_index(line),
        UiGridPlacement::Span(span) => taffy::GridPlacement::Span(span),
    }
}
