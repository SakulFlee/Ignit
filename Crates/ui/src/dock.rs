//! Docking tree, tab strips, splitter interaction, and the 3D viewport rect.
//!
//! A dock layout partitions the host window into panels and one optional
//! viewport leaf. Docked panels shrink the rendered scene instead of overlaying
//! it; windows that are not present in the tree keep their floating behaviour.
//!
//! The model is renderer-agnostic. [`UiViewportRect`] is published as a resource
//! and `ignit_ui_render` forwards it to the engine runtime, which applies the
//! camera aspect and the renderer's scene viewport.

use std::collections::{HashMap, HashSet};

use ignit_ecs::{Entity, World};
use ignit_serialization::DocumentFormat;
use serde::{Deserialize, Serialize};

use crate::forest::UiForest;
use crate::geometry::{UiPoint, UiRect};
use crate::id::UiId;
use crate::input::{UiInputState, UiModifiers};
use crate::layout::{UiDimension, UiEdges, UiLayout};
use crate::node::{UiDirty, UiInteraction, UiNode, UiView};
use crate::style::{UiColor, UiCursorIcon, UiImage, UiImageStyle, UiStyle};
use crate::widgets::{FLOATING_WINDOW_TITLE_HEIGHT, UiWidget, UiWidgetSpec};

/// Reserved dock-window ID that addresses the scene/game viewport.
///
/// The viewport is a normal dock item: it can share a tab group with panels,
/// be dragged between leaves, and be closed and reopened. Application UI IDs
/// must not use this value.
pub const VIEWPORT_WINDOW: &str = "__ignit_viewport";

/// Reserved UI ID of the optional floating viewport window.
pub const FLOATING_VIEWPORT_WINDOW: &str = "__ignit_viewport_window";

/// Reserved UI ID of the scene image inside the floating viewport window.
pub const FLOATING_VIEWPORT_BODY: &str = "__ignit_viewport_body";

/// Reserved texture name sampled by [`FLOATING_VIEWPORT_BODY`].
///
/// `ignit_ui_render` registers the offscreen scene target under this name.
pub const SCENE_VIEWPORT_TEXTURE: &str = "__ignit_scene_viewport";
/// Texture name the debug UI uses for the render-stage tile atlas.
pub const DEBUG_VIEW_ATLAS_TEXTURE: &str = "__ignit_debug_stage_atlas";

/// Whether `window` addresses the scene/game viewport.
pub fn is_viewport_window(window: &UiId) -> bool {
    window.as_str() == VIEWPORT_WINDOW
}

fn viewport_id() -> UiId {
    UiId::from(VIEWPORT_WINDOW)
}

/// Where the viewport currently lives.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum UiViewportMode {
    /// The viewport is a dock item in the tree.
    #[default]
    Docked,
    /// The viewport is shown in a floating window.
    Floating {
        /// Logical rectangle of the floating viewport window.
        rect: UiRect,
    },
    /// The viewport is closed.
    Closed,
}

/// Anchor used to restore a closed docked viewport next to its old panel.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UiDockViewportPlacement {
    /// Window whose current leaf receives the viewport again.
    pub anchor: Option<UiId>,
    /// Side of the anchor leaf, or [`UiDockSide::Center`] to rejoin its tabs.
    pub side: UiDockSide,
}

/// Axis split by a [`UiDockNode::Split`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum UiDockAxis {
    /// Children are laid out left/right.
    #[default]
    Horizontal,
    /// Children are stacked top/bottom.
    Vertical,
}

impl UiDockAxis {
    /// Whether this split axis lays children left/right.
    pub fn is_horizontal(self) -> bool {
        matches!(self, Self::Horizontal)
    }
}

/// Side used when docking a window next to a leaf.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum UiDockSide {
    /// Dock to the left of the leaf.
    Left,
    /// Dock to the right of the leaf.
    Right,
    /// Dock above the leaf.
    Top,
    /// Dock below the leaf.
    Bottom,
    /// Add the window to the existing leaf as an inactive tab.
    Center,
}

impl UiDockSide {
    /// Chooses the dominant docking side from a drag direction.
    pub fn from_direction(dx: f32, dy: f32) -> Self {
        if dx.abs() > dy.abs() {
            if dx < 0.0 { Self::Left } else { Self::Right }
        } else if dy < 0.0 {
            Self::Top
        } else {
            Self::Bottom
        }
    }
}

/// One node in the dock tree.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum UiDockNode {
    /// Split two children along `axis`.
    Split {
        /// Axis split by this node.
        axis: UiDockAxis,
        /// Share of the first child, clamped while laying out.
        ratio: f32,
        /// First (left/top) child.
        first: Box<UiDockNode>,
        /// Second (right/bottom) child.
        second: Box<UiDockNode>,
    },
    /// Tab group of windows with one active tab.
    Tabs {
        /// Active tab index. Out-of-range values fall back to the first tab.
        active: usize,
        /// Window IDs in tab order.
        tabs: Vec<UiId>,
    },
    /// A leaf holding one window.
    Leaf {
        /// `None` is the legacy form of the scene/game viewport.
        window: Option<UiId>,
    },
    /// No panels and no viewport. The dock still reserves its area, so the
    /// editor can reopen a window from a menu.
    Empty,
}

impl Default for UiDockNode {
    fn default() -> Self {
        Self::viewport()
    }
}

impl UiDockNode {
    /// Creates a split whose children are both viewport leaves.
    pub fn split(axis: UiDockAxis, ratio: f32) -> Self {
        Self::Split {
            axis,
            ratio,
            first: Box::new(Self::viewport()),
            second: Box::new(Self::viewport()),
        }
    }

    /// Creates a split from two explicit child nodes.
    pub fn split_with(axis: UiDockAxis, ratio: f32, first: UiDockNode, second: UiDockNode) -> Self {
        Self::Split {
            axis,
            ratio,
            first: Box::new(first),
            second: Box::new(second),
        }
    }

    /// Creates a leaf holding `window`.
    pub fn leaf(window: impl Into<UiId>) -> Self {
        Self::Leaf {
            window: Some(window.into()),
        }
    }

    /// Creates a leaf containing the reserved scene viewport.
    pub fn viewport() -> Self {
        Self::Leaf {
            window: Some(viewport_id()),
        }
    }

    /// Creates an empty dock node that still reserves area.
    pub fn empty() -> Self {
        Self::Empty
    }

    /// Creates a tab group with the given windows and first tab active.
    pub fn tabs(tabs: impl IntoIterator<Item = impl Into<UiId>>) -> Self {
        Self::Tabs {
            active: 0,
            tabs: tabs.into_iter().map(Into::into).collect(),
        }
    }

    fn window_is_viewport(window: Option<&UiId>) -> bool {
        window.is_none_or(is_viewport_window)
    }

    /// Whether this node contains only the scene/game viewport.
    pub fn is_viewport(&self) -> bool {
        match self {
            Self::Leaf { window } => Self::window_is_viewport(window.as_ref()),
            Self::Tabs { tabs, .. } => tabs.len() == 1 && is_viewport_window(&tabs[0]),
            Self::Split { .. } | Self::Empty => false,
        }
    }

    /// Active window for a leaf or tab node.
    pub fn active_window(&self) -> Option<&UiId> {
        match self {
            Self::Leaf { window } => window.as_ref(),
            Self::Tabs { active, tabs } => tabs.get(*active).or_else(|| tabs.first()),
            Self::Split { .. } | Self::Empty => None,
        }
    }

    fn contains_window(&self, window: &UiId) -> bool {
        match self {
            Self::Leaf { window: current } => current.as_ref() == Some(window),
            Self::Tabs { tabs, .. } => tabs.contains(window),
            Self::Split { first, second, .. } => {
                first.contains_window(window) || second.contains_window(window)
            }
            Self::Empty => false,
        }
    }

    fn windows_into(&self, out: &mut Vec<UiId>) {
        match self {
            Self::Leaf {
                window: Some(window),
            } => out.push(window.clone()),
            Self::Tabs { tabs, .. } => out.extend(tabs.iter().cloned()),
            Self::Leaf { window: None } | Self::Empty => {}
            Self::Split { first, second, .. } => {
                first.windows_into(out);
                second.windows_into(out);
            }
        }
    }

    fn has_viewport(&self) -> bool {
        match self {
            Self::Leaf { window } => Self::window_is_viewport(window.as_ref()),
            Self::Tabs { tabs, .. } => tabs.iter().any(is_viewport_window),
            Self::Split { first, second, .. } => first.has_viewport() || second.has_viewport(),
            Self::Empty => false,
        }
    }

    fn focus_window(&mut self, window: &UiId) -> bool {
        match self {
            Self::Leaf { window: current } => current.as_ref() == Some(window),
            Self::Tabs { active, tabs } => {
                if let Some(index) = tabs.iter().position(|tab| tab == window) {
                    *active = index;
                    true
                } else {
                    false
                }
            }
            Self::Split { first, second, .. } => {
                first.focus_window(window) || second.focus_window(window)
            }
            Self::Empty => false,
        }
    }

    fn prune_windows(self, keep: &HashSet<UiId>) -> Option<Self> {
        match self {
            Self::Leaf { window: None } => Some(Self::viewport()),
            Self::Leaf {
                window: Some(window),
            } => (keep.contains(&window) || is_viewport_window(&window)).then_some(Self::Leaf {
                window: Some(window),
            }),
            Self::Tabs { active, tabs } => {
                let active_window = tabs.get(active).cloned();
                let tabs: Vec<UiId> = tabs
                    .into_iter()
                    .filter(|window| keep.contains(window) || is_viewport_window(window))
                    .collect();
                match tabs.len() {
                    0 => None,
                    1 => Some(Self::Leaf {
                        window: tabs.into_iter().next(),
                    }),
                    _ => {
                        let active = active_window
                            .and_then(|window| tabs.iter().position(|tab| *tab == window))
                            .unwrap_or(0);
                        Some(Self::Tabs { active, tabs })
                    }
                }
            }
            Self::Split {
                axis,
                ratio,
                first,
                second,
            } => match (first.prune_windows(keep), second.prune_windows(keep)) {
                (Some(first), Some(second)) => Some(Self::Split {
                    axis,
                    ratio,
                    first: Box::new(first),
                    second: Box::new(second),
                }),
                (Some(node), None) | (None, Some(node)) => Some(node),
                (None, None) => None,
            },
            Self::Empty => Some(Self::Empty),
        }
    }

    fn dock_at(&mut self, path: &[usize], window: UiId, side: UiDockSide) -> Result<(), String> {
        if let Some((&branch, rest)) = path.split_first() {
            match self {
                Self::Split { first, second, .. } => match branch {
                    0 => first.dock_at(rest, window, side),
                    1 => second.dock_at(rest, window, side),
                    _ => Err("invalid dock path".to_string()),
                },
                _ => Err("dock path does not point at a split".to_string()),
            }
        } else {
            match self {
                Self::Empty => {
                    *self = Self::leaf(window);
                    Ok(())
                }
                Self::Leaf { window: current } => {
                    let is_viewport = Self::window_is_viewport(current.as_ref());
                    if side == UiDockSide::Center {
                        let existing = if is_viewport {
                            Some(viewport_id())
                        } else {
                            current.clone()
                        };
                        if let Some(existing) = existing {
                            if existing == window {
                                return Ok(());
                            }
                            *self = Self::Tabs {
                                active: 1,
                                tabs: vec![existing, window],
                            };
                            Ok(())
                        } else {
                            *self = Self::leaf(window);
                            Ok(())
                        }
                    } else {
                        let viewport = if is_viewport {
                            Self::viewport()
                        } else {
                            self.clone()
                        };
                        let docked = Self::leaf(window);
                        let first_is_window = matches!(side, UiDockSide::Left | UiDockSide::Top);
                        *self = Self::split_with(
                            if matches!(side, UiDockSide::Left | UiDockSide::Right) {
                                UiDockAxis::Horizontal
                            } else {
                                UiDockAxis::Vertical
                            },
                            if first_is_window { 0.24 } else { 0.76 },
                            if first_is_window {
                                docked.clone()
                            } else {
                                viewport.clone()
                            },
                            if first_is_window { viewport } else { docked },
                        );
                        Ok(())
                    }
                }
                Self::Tabs { tabs, active } => {
                    if side == UiDockSide::Center {
                        if !tabs.contains(&window) {
                            tabs.push(window);
                            *active = tabs.len() - 1;
                        } else if let Some(index) = tabs.iter().position(|tab| *tab == window) {
                            *active = index;
                        }
                        Ok(())
                    } else {
                        // Split around the whole tab group instead of tabbing
                        // into it. Used when restoring the viewport next to a
                        // tabbed sibling.
                        let existing = self.clone();
                        let docked = Self::leaf(window);
                        let horizontal = matches!(side, UiDockSide::Left | UiDockSide::Right);
                        let first_is_window = matches!(side, UiDockSide::Left | UiDockSide::Top);
                        *self = Self::split_with(
                            if horizontal {
                                UiDockAxis::Horizontal
                            } else {
                                UiDockAxis::Vertical
                            },
                            if first_is_window { 0.24 } else { 0.76 },
                            if first_is_window {
                                docked.clone()
                            } else {
                                existing.clone()
                            },
                            if first_is_window { existing } else { docked },
                        );
                        Ok(())
                    }
                }
                Self::Split { .. } => Err("dock path does not point at a leaf".to_string()),
            }
        }
    }

    fn remove_window(&mut self, window: &UiId) -> Option<Self> {
        match self {
            Self::Leaf { window: current } => {
                // A legacy `Leaf { window: None }` still means the viewport.
                let removing_viewport =
                    is_viewport_window(window) && Self::window_is_viewport(current.as_ref());
                if current.as_ref() == Some(window) || removing_viewport {
                    None
                } else {
                    Some(self.clone())
                }
            }
            Self::Tabs { active, tabs } => {
                tabs.retain(|tab| tab != window);
                if tabs.is_empty() {
                    return None;
                }
                if *active >= tabs.len() {
                    *active = tabs.len() - 1;
                }
                Some(self.clone())
            }
            Self::Split {
                axis,
                ratio,
                first,
                second,
            } => {
                let first = first.remove_window(window);
                let second = second.remove_window(window);
                match (first, second) {
                    (Some(first), Some(second)) => Some(Self::Split {
                        axis: *axis,
                        ratio: *ratio,
                        first: Box::new(first),
                        second: Box::new(second),
                    }),
                    (Some(node), None) | (None, Some(node)) => Some(node),
                    (None, None) => None,
                }
            }
            Self::Empty => Some(Self::Empty),
        }
    }

    fn collect_regions(
        &self,
        path: &mut Vec<usize>,
        rect: UiRect,
        minimum: f32,
        out: &mut UiDockRegions,
    ) {
        match self {
            Self::Leaf { window } => {
                let tabs: Vec<UiId> = window.iter().cloned().collect();
                let is_viewport = Self::window_is_viewport(window.as_ref());
                let region = UiDockRegion {
                    path: path.clone(),
                    rect,
                    tabs,
                    active: 0,
                    is_viewport,
                    viewport_active: is_viewport,
                };
                if is_viewport {
                    // The viewport always carries a tab strip so it can be
                    // dragged and undocked like a panel.
                    out.viewport = Some(UiRect::new(
                        rect.x,
                        rect.y + TAB_STRIP_HEIGHT,
                        rect.width,
                        (rect.height - TAB_STRIP_HEIGHT).max(0.0),
                    ));
                    out.viewport_path = Some(path.clone());
                }
                out.leaves.push(region);
            }
            Self::Tabs { active, tabs } => {
                let active = (*active).min(tabs.len().saturating_sub(1));
                let contains_viewport = tabs.iter().any(is_viewport_window);
                let viewport_active = tabs
                    .get(active)
                    .or_else(|| tabs.first())
                    .is_some_and(is_viewport_window);
                let is_viewport = tabs.len() == 1 && contains_viewport;
                let strip = tabs.len() > 1 || is_viewport;
                if contains_viewport {
                    out.viewport_path = Some(path.clone());
                    if viewport_active {
                        out.viewport = Some(if strip {
                            UiRect::new(
                                rect.x,
                                rect.y + TAB_STRIP_HEIGHT,
                                rect.width,
                                (rect.height - TAB_STRIP_HEIGHT).max(0.0),
                            )
                        } else {
                            rect
                        });
                    }
                }
                out.leaves.push(UiDockRegion {
                    path: path.clone(),
                    rect,
                    tabs: tabs.clone(),
                    active,
                    is_viewport,
                    viewport_active,
                });
            }
            Self::Empty => {}
            Self::Split {
                axis,
                ratio,
                first,
                second,
            } => {
                let length = if axis.is_horizontal() {
                    rect.width
                } else {
                    rect.height
                };
                let min_ratio = if length > 0.0 {
                    (minimum / length).clamp(0.0, 0.5)
                } else {
                    0.0
                };
                let ratio = ratio.clamp(min_ratio, 1.0 - min_ratio);
                if axis.is_horizontal() {
                    let first_width = rect.width * ratio;
                    out.splitters.push(UiDockSplitter {
                        path: path.clone(),
                        axis: *axis,
                        rect: UiRect::new(
                            rect.x + first_width - SPLITTER_HALF,
                            rect.y,
                            SPLITTER_HALF * 2.0,
                            rect.height,
                        ),
                        ratio,
                        total: rect.width,
                        min_ratio,
                        max_ratio: 1.0 - min_ratio,
                    });
                    path.push(0);
                    first.collect_regions(
                        path,
                        UiRect::new(rect.x, rect.y, first_width, rect.height),
                        minimum,
                        out,
                    );
                    path.pop();
                    path.push(1);
                    second.collect_regions(
                        path,
                        UiRect::new(
                            rect.x + first_width,
                            rect.y,
                            rect.width - first_width,
                            rect.height,
                        ),
                        minimum,
                        out,
                    );
                    path.pop();
                } else {
                    let first_height = rect.height * ratio;
                    out.splitters.push(UiDockSplitter {
                        path: path.clone(),
                        axis: *axis,
                        rect: UiRect::new(
                            rect.x,
                            rect.y + first_height - SPLITTER_HALF,
                            rect.width,
                            SPLITTER_HALF * 2.0,
                        ),
                        ratio,
                        total: rect.height,
                        min_ratio,
                        max_ratio: 1.0 - min_ratio,
                    });
                    path.push(0);
                    first.collect_regions(
                        path,
                        UiRect::new(rect.x, rect.y, rect.width, first_height),
                        minimum,
                        out,
                    );
                    path.pop();
                    path.push(1);
                    second.collect_regions(
                        path,
                        UiRect::new(
                            rect.x,
                            rect.y + first_height,
                            rect.width,
                            rect.height - first_height,
                        ),
                        minimum,
                        out,
                    );
                    path.pop();
                }
            }
        }
    }

    fn set_ratio(&mut self, path: &[usize], ratio: f32) -> bool {
        match self {
            Self::Split {
                ratio: current,
                first,
                second,
                ..
            } => {
                if let Some((&branch, rest)) = path.split_first() {
                    match branch {
                        0 => first.set_ratio(rest, ratio),
                        1 => second.set_ratio(rest, ratio),
                        _ => false,
                    }
                } else {
                    *current = ratio.clamp(0.0, 1.0);
                    true
                }
            }
            _ => false,
        }
    }

    fn set_active(&mut self, path: &[usize], active: usize) -> bool {
        if let Some((&branch, rest)) = path.split_first() {
            match self {
                Self::Split { first, second, .. } => match branch {
                    0 => first.set_active(rest, active),
                    1 => second.set_active(rest, active),
                    _ => false,
                },
                _ => false,
            }
        } else {
            match self {
                Self::Tabs {
                    active: current,
                    tabs,
                } if active < tabs.len() => {
                    *current = active;
                    true
                }
                _ => false,
            }
        }
    }

    fn reorder_tab(&mut self, path: &[usize], from: usize, to: usize) -> bool {
        if let Some((&branch, rest)) = path.split_first() {
            match self {
                Self::Split { first, second, .. } => match branch {
                    0 => first.reorder_tab(rest, from, to),
                    1 => second.reorder_tab(rest, from, to),
                    _ => false,
                },
                _ => false,
            }
        } else {
            match self {
                Self::Tabs { active, tabs } => {
                    if from >= tabs.len() || to >= tabs.len() || from == to {
                        return false;
                    }
                    let moved = tabs.remove(from);
                    tabs.insert(to, moved);
                    *active = to;
                    true
                }
                _ => false,
            }
        }
    }

    fn take_tab(&mut self, path: &[usize], index: usize) -> Option<UiId> {
        if let Some((&branch, rest)) = path.split_first() {
            match self {
                Self::Split { first, second, .. } => match branch {
                    0 => first.take_tab(rest, index),
                    1 => second.take_tab(rest, index),
                    _ => None,
                },
                _ => None,
            }
        } else {
            match self {
                Self::Tabs { active, tabs } => {
                    if index >= tabs.len() {
                        return None;
                    }
                    let removed = tabs.remove(index);
                    if tabs.is_empty() {
                        return Some(removed);
                    }
                    if *active >= tabs.len() {
                        *active = tabs.len() - 1;
                    }
                    Some(removed)
                }
                _ => None,
            }
        }
    }
}

const SPLITTER_HALF: f32 = 3.0;
/// Height of a dock tab strip, in logical pixels.
pub const TAB_STRIP_HEIGHT: f32 = 30.0;
/// Width reserved for a close button at the right edge of a tab.
pub(crate) const TAB_CLOSE_SLOT: f32 = 26.0;
/// Edge length of the close button drawn in a tab.
const TAB_CLOSE_SIZE: f32 = 20.0;

/// Marker for a dock-owned tab strip rendered by the `Tabs` widget.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct UiDockStrip;

/// Rectangle of the close button at the right edge of tab `index`.
pub(crate) fn tab_close_rect(strip: UiRect, tabs: usize, index: usize) -> Option<UiRect> {
    if tabs == 0 || index >= tabs {
        return None;
    }
    let tab_width = strip.width / tabs as f32;
    let x = strip.x + (index as f32 + 1.0) * tab_width - TAB_CLOSE_SLOT;
    let y = strip.y + (strip.height - TAB_CLOSE_SIZE) * 0.5;
    Some(UiRect::new(x, y, TAB_CLOSE_SIZE, TAB_CLOSE_SIZE))
}

/// Index of the tab close button under `point`.
pub(crate) fn tab_close_at(strip: UiRect, tabs: usize, point: UiPoint) -> Option<usize> {
    (0..tabs)
        .find(|index| tab_close_rect(strip, tabs, *index).is_some_and(|rect| rect.contains(point)))
}

/// Rectangle of the close button in a non-tabbed window's title bar.
pub(crate) fn window_close_rect(window: UiRect) -> UiRect {
    UiRect::new(
        window.x + window.width - TAB_CLOSE_SLOT,
        window.y + (FLOATING_WINDOW_TITLE_HEIGHT - TAB_CLOSE_SIZE) * 0.5,
        TAB_CLOSE_SIZE,
        TAB_CLOSE_SIZE,
    )
}

/// Edge length of the dock-lock toggle in a floating window's title bar.
const DOCK_LOCK_SIZE: f32 = 20.0;
/// Inset from the window's right edge to the dock-lock toggle.
///
/// The toggle sits left of the title-bar close buttons, which start 6 pixels
/// from the right edge and are 20 pixels wide.
const DOCK_LOCK_RIGHT_INSET: f32 = 30.0;
/// Inset from the window's top edge to the dock-lock toggle.
const DOCK_LOCK_TOP_INSET: f32 = 5.0;

/// Rectangle of the dock-lock toggle inside a floating window.
pub fn dock_lock_rect(window: UiRect) -> UiRect {
    UiRect::new(
        window.x + window.width - DOCK_LOCK_RIGHT_INSET - DOCK_LOCK_SIZE,
        window.y + DOCK_LOCK_TOP_INSET,
        DOCK_LOCK_SIZE,
        DOCK_LOCK_SIZE,
    )
}

/// One laid-out dock leaf.
#[derive(Clone, Debug, PartialEq)]
pub struct UiDockRegion {
    /// Tree path of branch indices to this leaf.
    pub path: Vec<usize>,
    /// Laid-out rectangle in logical pixels.
    pub rect: UiRect,
    /// Windows in this leaf in tab order.
    pub tabs: Vec<UiId>,
    /// Active tab index.
    pub active: usize,
    /// The region shows only the scene/game viewport.
    pub is_viewport: bool,
    /// The active tab is the scene/game viewport.
    pub viewport_active: bool,
}

impl UiDockRegion {
    /// Returns the active tab window, falling back to the first tab.
    pub fn active_window(&self) -> Option<&UiId> {
        self.tabs.get(self.active).or_else(|| self.tabs.first())
    }
}

/// A draggable divider between the two children of a split.
#[derive(Clone, Debug, PartialEq)]
pub struct UiDockSplitter {
    /// Tree path of branch indices to this splitter.
    pub path: Vec<usize>,
    /// Axis along which the splitter moves.
    pub axis: UiDockAxis,
    /// Laid-out splitter rectangle.
    pub rect: UiRect,
    /// Current split ratio.
    pub ratio: f32,
    /// Total length along the split axis.
    pub total: f32,
    /// Minimum allowed ratio for the first child.
    pub min_ratio: f32,
    /// Maximum allowed ratio for the first child.
    pub max_ratio: f32,
}

/// Result of laying out a dock tree in a host rectangle.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct UiDockRegions {
    /// Laid-out leaves.
    pub leaves: Vec<UiDockRegion>,
    /// Laid-out splitters.
    pub splitters: Vec<UiDockSplitter>,
    /// Reserved viewport rectangle, if the viewport is actively docked.
    pub viewport: Option<UiRect>,
    /// Tree path to the viewport leaf.
    pub viewport_path: Option<Vec<usize>>,
}

/// Serializable dock tree plus split minimums.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UiDockLayout {
    /// Root node of the dock tree.
    pub root: UiDockNode,
    /// Minimum logical size of a split child.
    pub minimum: f32,
    /// Where the viewport lives. `Floating` and `Closed` are only valid when
    /// the tree does not contain the viewport window.
    pub viewport_mode: UiViewportMode,
    /// Windows the user pinned to stay floating. A locked window keeps its
    /// placement when it is dragged over a dock target.
    #[serde(default)]
    pub locked: Vec<UiId>,
}

impl Default for UiDockLayout {
    fn default() -> Self {
        Self {
            root: UiDockNode::viewport(),
            minimum: 140.0,
            viewport_mode: UiViewportMode::Docked,
            locked: Vec::new(),
        }
    }
}

impl UiDockLayout {
    /// Creates a layout rooted at `root`.
    pub fn new(root: UiDockNode) -> Self {
        Self {
            root,
            ..Default::default()
        }
    }

    /// Creates the default layout containing only the viewport.
    pub fn viewport() -> Self {
        Self::default()
    }

    /// Replaces the legacy `Leaf { window: None }` representation and keeps the
    /// viewport mode consistent with the tree.
    fn normalize(&mut self) {
        normalize_node(&mut self.root);
        let has_viewport = self.root.has_viewport();
        match self.viewport_mode {
            UiViewportMode::Docked if !has_viewport => {
                self.viewport_mode = UiViewportMode::Closed;
            }
            UiViewportMode::Floating { .. } | UiViewportMode::Closed if has_viewport => {
                self.viewport_mode = UiViewportMode::Docked;
            }
            _ => {}
        }
    }

    /// Parses a dock layout, normalizes legacy nodes, and validates it.
    pub fn from_source(source: &str, format: DocumentFormat) -> Result<Self, String> {
        let mut layout: Self = format.parse(source)?;
        layout.normalize();
        layout.validate()?;
        Ok(layout)
    }

    /// Serializes the layout in `format`.
    pub fn to_source(&self, format: DocumentFormat) -> Result<String, String> {
        format.serialize(self)
    }

    /// Parses a RON dock layout.
    pub fn from_ron(source: &str) -> Result<Self, String> {
        Self::from_source(source, DocumentFormat::Ron)
    }

    /// Serializes the layout as canonical RON.
    pub fn to_ron(&self) -> Result<String, String> {
        self.to_source(DocumentFormat::Ron)
    }

    /// Checks unique non-empty window IDs, positive minimum, and locks.
    pub fn validate(&self) -> Result<(), String> {
        let mut windows = Vec::new();
        self.root.windows_into(&mut windows);
        let mut unique = HashSet::new();
        for window in &windows {
            if window.is_empty() {
                return Err("dock layout contains an empty window ID".to_string());
            }
            if !unique.insert(window.clone()) {
                return Err(format!("dock layout contains '{window}' more than once"));
            }
        }
        if self.minimum <= 0.0 {
            return Err("dock minimum must be positive".to_string());
        }
        let mut locked = HashSet::new();
        for window in &self.locked {
            if window.is_empty() {
                return Err("dock layout contains an empty locked window ID".to_string());
            }
            if !locked.insert(window.clone()) {
                return Err(format!("dock layout locks '{window}' more than once"));
            }
        }
        Ok(())
    }

    /// Lays out leaves and splitters inside `bounds`.
    pub fn regions(&self, bounds: UiRect) -> UiDockRegions {
        let mut regions = UiDockRegions::default();
        let mut path = Vec::new();
        self.root
            .collect_regions(&mut path, bounds, self.minimum.max(1.0), &mut regions);
        regions
    }

    /// Returns the viewport rectangle for `bounds`, if visible.
    pub fn viewport_rect(&self, bounds: UiRect) -> Option<UiRect> {
        self.regions(bounds).viewport
    }

    /// Whether the tree contains only the viewport leaf.
    pub fn is_default_viewport(&self) -> bool {
        self.root.is_viewport()
    }

    /// Whether `window` is present in the dock tree.
    pub fn contains(&self, window: &UiId) -> bool {
        self.root.contains_window(window)
    }

    /// Lists non-viewport windows in tree order.
    pub fn windows(&self) -> Vec<UiId> {
        let mut windows = Vec::new();
        self.root.windows_into(&mut windows);
        windows.retain(|window| !is_viewport_window(window));
        windows
    }

    /// Windows that were pinned to stay floating.
    pub fn locked_windows(&self) -> &[UiId] {
        &self.locked
    }

    /// Whether `window` is pinned and must not dock by drag and drop.
    pub fn is_locked(&self, window: &UiId) -> bool {
        self.locked.contains(window)
    }

    /// Pins or unpins a window and returns whether the state changed.
    pub fn set_locked(&mut self, window: UiId, locked: bool) -> bool {
        if locked {
            if self.locked.contains(&window) {
                return false;
            }
            self.locked.push(window);
            true
        } else if let Some(index) = self.locked.iter().position(|id| *id == window) {
            self.locked.remove(index);
            true
        } else {
            false
        }
    }

    /// Whether the layout still contains the scene viewport.
    pub fn has_viewport(&self) -> bool {
        self.root.has_viewport()
    }

    /// Whether the docked viewport tab is the active tab of its group.
    pub fn viewport_active(&self) -> bool {
        self.regions(UiRect::new(0.0, 0.0, 1000.0, 1000.0))
            .viewport
            .is_some()
    }

    /// Activates the tab containing `window` and returns whether it was found.
    pub fn focus_window(&mut self, window: &UiId) -> bool {
        self.root.focus_window(window)
    }

    /// Removes windows that are not in `keep` and collapses empty nodes.
    ///
    /// The viewport is always kept; a layout without a viewport is not
    /// re-populated, so a closed viewport stays closed across restores.
    /// Locks for windows that no longer exist are dropped as well.
    pub fn prune_windows(&mut self, keep: &HashSet<UiId>) -> bool {
        let previous = self.root.clone();
        let locked = self.locked.clone();
        let root = std::mem::take(&mut self.root);
        self.root = root.prune_windows(keep).unwrap_or(UiDockNode::Empty);
        self.normalize();
        self.locked
            .retain(|window| keep.contains(window) || is_viewport_window(window));
        self.root != previous || self.locked != locked
    }

    /// Docks `window` at `path`. The path must point at a leaf or tab node.
    pub fn dock_window(
        &mut self,
        window: UiId,
        path: &[usize],
        side: UiDockSide,
    ) -> Result<(), String> {
        // Resolve a stable anchor inside the target before removing the dragged
        // window. Removing the window can collapse the tree and shift paths.
        let target = self.root.leaf_at(path).cloned();
        let anchor = target.as_ref().and_then(|node| match node {
            UiDockNode::Leaf { window } => window.clone(),
            UiDockNode::Tabs { tabs, .. } => tabs.first().cloned(),
            UiDockNode::Split { .. } | UiDockNode::Empty => None,
        });
        let target_viewport = target.as_ref().is_some_and(UiDockNode::is_viewport);
        if anchor.as_ref() == Some(&window) {
            return Ok(());
        }
        let docks_viewport = is_viewport_window(&window);
        if self.root.contains_window(&window) {
            self.remove_window(&window);
        }
        let path = if let Some(anchor) = anchor {
            self.root
                .path_of_window(&anchor)
                .unwrap_or_else(|| path.to_vec())
        } else if target_viewport {
            self.root
                .path_of_viewport()
                .unwrap_or_else(|| path.to_vec())
        } else {
            path.to_vec()
        };
        self.root.dock_at(&path, window, side)?;
        if docks_viewport {
            self.viewport_mode = UiViewportMode::Docked;
        }
        Ok(())
    }

    /// Adds a window to a leaf as a tab.
    pub fn add_tab(&mut self, path: &[usize], window: UiId) -> Result<(), String> {
        self.dock_window(window, path, UiDockSide::Center)
    }

    /// Removes a window from the tree and collapses empty nodes; returns whether it existed.
    pub fn remove_window(&mut self, window: &UiId) -> bool {
        let removing_viewport = is_viewport_window(window);
        match self.root.remove_window(window) {
            Some(root) => {
                self.root = root;
            }
            None => {
                self.root = UiDockNode::Empty;
            }
        }
        if removing_viewport {
            self.viewport_mode = UiViewportMode::Closed;
        }
        true
    }

    /// Removes a window from its dock leaf.
    pub fn undock(&mut self, window: &UiId) -> bool {
        self.remove_window(window)
    }

    /// Sets the split ratio at `path`.
    pub fn set_ratio(&mut self, path: &[usize], ratio: f32) -> bool {
        self.root.set_ratio(path, ratio)
    }

    /// Selects the active tab at `path`.
    pub fn set_active(&mut self, path: &[usize], active: usize) -> bool {
        self.root.set_active(path, active)
    }

    /// Moves a tab within its group at `path`.
    pub fn reorder_tab(&mut self, path: &[usize], from: usize, to: usize) -> bool {
        self.root.reorder_tab(path, from, to)
    }

    /// Removes and returns the tab at `index` in `path`.
    pub fn close_tab(&mut self, path: &[usize], index: usize) -> Option<UiId> {
        let window = self.root.take_tab(path, index)?;
        // A tab node that lost its last tab must collapse into its sibling.
        if self.root.is_empty_tabs_at(path) {
            self.remove_window(&window);
        }
        if is_viewport_window(&window) {
            self.viewport_mode = UiViewportMode::Closed;
        }
        Some(window)
    }

    /// Splits the viewport on `side` and docks `window` there.
    pub fn dock_into_viewport(&mut self, window: UiId, side: UiDockSide) -> Result<(), String> {
        let path = self
            .root
            .path_of_viewport()
            .ok_or_else(|| "dock layout has no viewport".to_string())?;
        self.dock_window(window, &path, side)
    }

    /// Splits the whole dock tree on `side`, so the window spans the full
    /// height or width instead of being sandwiched inside the viewport split.
    pub fn dock_root(&mut self, window: UiId, side: UiDockSide) -> Result<(), String> {
        let horizontal = matches!(side, UiDockSide::Left | UiDockSide::Right);
        let first_is_window = matches!(side, UiDockSide::Left | UiDockSide::Top);
        if matches!(side, UiDockSide::Center) {
            return Err("cannot dock at the centre of the root".to_string());
        }
        if self.root.contains_window(&window) {
            self.remove_window(&window);
        }
        if matches!(self.root, UiDockNode::Empty) {
            self.root = UiDockNode::leaf(window);
            return Ok(());
        }
        let existing = std::mem::take(&mut self.root);
        let docked = UiDockNode::leaf(window);
        let axis = if horizontal {
            UiDockAxis::Horizontal
        } else {
            UiDockAxis::Vertical
        };
        self.root = if first_is_window {
            UiDockNode::split_with(axis, 0.24, docked, existing)
        } else {
            UiDockNode::split_with(axis, 0.76, existing, docked)
        };
        Ok(())
    }

    /// Removes the viewport from the tree and records where to put it back.
    ///
    /// Returns `None` when the layout has no docked viewport.
    pub fn remove_viewport(&mut self) -> Option<UiDockViewportPlacement> {
        let path = self.root.path_of_viewport()?;
        let placement = self.viewport_placement(&path);
        if let Some(window) = self.root.leaf_at(&path).and_then(|node| match node {
            UiDockNode::Leaf { window } => window.clone(),
            UiDockNode::Tabs { active, tabs } => tabs
                .get((*active).min(tabs.len().saturating_sub(1)))
                .filter(|tab| is_viewport_window(tab))
                .cloned()
                .or_else(|| tabs.iter().find(|tab| is_viewport_window(tab)).cloned()),
            _ => None,
        }) {
            self.remove_window(&window);
        } else {
            self.remove_window(&viewport_id());
        }
        Some(placement)
    }

    fn viewport_placement(&self, path: &[usize]) -> UiDockViewportPlacement {
        if let Some(node) = self.root.leaf_at(path)
            && let UiDockNode::Tabs { tabs, .. } = node
            && tabs.len() > 1
        {
            let anchor = tabs.iter().find(|tab| !is_viewport_window(tab)).cloned();
            return UiDockViewportPlacement {
                anchor,
                side: UiDockSide::Center,
            };
        }
        if let Some((&branch, rest)) = path.split_last() {
            let mut sibling = None;
            let parent_path = rest;
            if let Some(parent) = self.root.leaf_at(parent_path)
                && let UiDockNode::Split { first, second, .. } = parent
            {
                let node = if branch == 0 { second } else { first };
                let mut windows = Vec::new();
                node.windows_into(&mut windows);
                sibling = windows.first().cloned();
            }
            let axis = self
                .root
                .leaf_at(parent_path)
                .and_then(|parent| match parent {
                    UiDockNode::Split { axis, .. } => Some(*axis),
                    _ => None,
                })
                .unwrap_or_default();
            if let Some(anchor) = sibling {
                let side = match (axis.is_horizontal(), branch) {
                    (true, 0) => UiDockSide::Left,
                    (true, _) => UiDockSide::Right,
                    (false, 0) => UiDockSide::Top,
                    (false, _) => UiDockSide::Bottom,
                };
                return UiDockViewportPlacement {
                    anchor: Some(anchor),
                    side,
                };
            }
        }
        UiDockViewportPlacement {
            anchor: None,
            side: UiDockSide::Right,
        }
    }

    /// Puts the viewport back at the recorded placement.
    pub fn restore_viewport(&mut self, placement: &UiDockViewportPlacement) -> Result<(), String> {
        if self.root.has_viewport() {
            self.viewport_mode = UiViewportMode::Docked;
            return Ok(());
        }
        let window = viewport_id();
        match &placement.anchor {
            Some(anchor) if self.root.contains_window(anchor) => {
                let path = self
                    .root
                    .path_of_window(anchor)
                    .ok_or_else(|| format!("dock anchor '{anchor}' disappeared"))?;
                self.dock_window(window.clone(), &path, placement.side)?;
            }
            _ => {
                self.dock_root(window.clone(), UiDockSide::Right)?;
            }
        }
        self.focus_window(&window);
        self.viewport_mode = UiViewportMode::Docked;
        Ok(())
    }

    /// Moves the docked viewport into the floating window.
    pub fn float_viewport(&mut self, rect: UiRect) -> Option<UiDockViewportPlacement> {
        let placement = if self.root.has_viewport() {
            let placement = self.remove_viewport();
            debug_assert!(
                placement.is_some(),
                "a layout that contains the viewport can remove it"
            );
            placement
        } else {
            None
        };
        self.viewport_mode = UiViewportMode::Floating { rect };
        placement
    }

    /// Docks the floating viewport at `path`.
    pub fn dock_floating_viewport(
        &mut self,
        path: &[usize],
        side: UiDockSide,
    ) -> Result<(), String> {
        self.dock_window(viewport_id(), path, side)?;
        self.viewport_mode = UiViewportMode::Docked;
        Ok(())
    }

    /// Closes the viewport from either mode.
    pub fn close_viewport(&mut self) -> Option<UiDockViewportPlacement> {
        let placement = if self.root.has_viewport() {
            let placement = self.remove_viewport();
            debug_assert!(
                placement.is_some(),
                "a layout that contains the viewport can remove it"
            );
            placement
        } else {
            None
        };
        self.viewport_mode = UiViewportMode::Closed;
        placement
    }

    /// Current viewport placement mode.
    pub fn viewport_mode(&self) -> UiViewportMode {
        self.viewport_mode
    }
}

fn normalize_node(node: &mut UiDockNode) {
    match node {
        UiDockNode::Leaf { window: None } => *node = UiDockNode::viewport(),
        UiDockNode::Split { first, second, .. } => {
            normalize_node(first);
            normalize_node(second);
        }
        UiDockNode::Tabs { tabs, .. } => {
            for tab in tabs.iter_mut() {
                if tab.is_empty() {
                    *tab = viewport_id();
                }
            }
        }
        _ => {}
    }
}

impl UiDockNode {
    fn leaf_at(&self, path: &[usize]) -> Option<&Self> {
        if let Some((&branch, rest)) = path.split_first() {
            match self {
                Self::Split { first, second, .. } => match branch {
                    0 => first.leaf_at(rest),
                    1 => second.leaf_at(rest),
                    _ => None,
                },
                _ => None,
            }
        } else {
            Some(self)
        }
    }

    fn path_of_window(&self, window: &UiId) -> Option<Vec<usize>> {
        self.path_to(|node| match node {
            Self::Leaf { window: current } => current.as_ref() == Some(window),
            Self::Tabs { tabs, .. } => tabs.contains(window),
            Self::Split { .. } | Self::Empty => false,
        })
    }

    fn path_of_viewport(&self) -> Option<Vec<usize>> {
        // `is_viewport` only matches a node that holds the viewport alone; the
        // viewport also counts as present when it shares a tab group, so the
        // path must follow `has_viewport` instead.
        self.path_to(|node| match node {
            Self::Leaf { window } => Self::window_is_viewport(window.as_ref()),
            Self::Tabs { tabs, .. } => tabs.iter().any(is_viewport_window),
            Self::Split { .. } | Self::Empty => false,
        })
    }

    fn path_to(&self, predicate: impl Fn(&Self) -> bool + Copy) -> Option<Vec<usize>> {
        if predicate(self) {
            return Some(Vec::new());
        }
        match self {
            Self::Split { first, second, .. } => {
                if let Some(mut path) = first.path_to(predicate) {
                    path.insert(0, 0);
                    return Some(path);
                }
                if let Some(mut path) = second.path_to(predicate) {
                    path.insert(0, 1);
                    return Some(path);
                }
                None
            }
            _ => None,
        }
    }

    fn is_empty_tabs_at(&self, path: &[usize]) -> bool {
        if let Some((&branch, rest)) = path.split_first() {
            match self {
                Self::Split { first, second, .. } => match branch {
                    0 => first.is_empty_tabs_at(rest),
                    1 => second.is_empty_tabs_at(rest),
                    _ => false,
                },
                _ => false,
            }
        } else {
            matches!(self, Self::Tabs { tabs, .. } if tabs.is_empty())
        }
    }
}

/// Logical rectangle reserved for the scene/game viewport.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UiViewportRect {
    /// Left edge in logical pixels.
    pub x: f32,
    /// Top edge in logical pixels.
    pub y: f32,
    /// Width in logical pixels.
    pub width: f32,
    /// Height in logical pixels.
    pub height: f32,
    /// False when the viewport tab is not active (closed, inactive, or absent).
    /// `ignit_ui_render` turns this into visible/hidden scene rendering.
    pub valid: bool,
}

impl Default for UiViewportRect {
    fn default() -> Self {
        Self {
            x: 0.0,
            y: 0.0,
            width: 0.0,
            height: 0.0,
            valid: false,
        }
    }
}

impl UiViewportRect {
    /// A valid viewport covering the full `width × height` surface.
    pub fn full(width: f32, height: f32) -> Self {
        Self {
            x: 0.0,
            y: 0.0,
            width,
            height,
            valid: true,
        }
    }

    /// A valid viewport covering `rect`.
    pub fn from_rect(rect: UiRect) -> Self {
        Self {
            x: rect.x,
            y: rect.y,
            width: rect.width,
            height: rect.height,
            valid: true,
        }
    }

    /// Returns the logical rectangle when valid.
    pub fn rect(self) -> Option<UiRect> {
        self.valid
            .then_some(UiRect::new(self.x, self.y, self.width, self.height))
    }

    /// Whether this is a valid full-surface viewport.
    pub fn is_full(self, width: f32, height: f32) -> bool {
        self.valid
            && self.x.abs() <= 0.5
            && self.y.abs() <= 0.5
            && (self.width - width).abs() <= 0.5
            && (self.height - height).abs() <= 0.5
    }

    /// Viewport aspect ratio when valid with positive height.
    pub fn aspect(self) -> Option<f32> {
        (self.valid && self.height > 0.0).then_some(self.width / self.height)
    }
}

#[derive(Clone, Debug)]
struct TabDrag {
    path: Vec<usize>,
    from: usize,
    window: UiId,
    start: UiPoint,
    current: UiPoint,
    moved: bool,
}

#[derive(Clone, Debug)]
enum DockDrag {
    Splitter {
        path: Vec<usize>,
        start: f32,
        base_ratio: f32,
        total: f32,
        min_ratio: f32,
        max_ratio: f32,
        horizontal: bool,
    },
    Window {
        window: UiId,
        start: UiPoint,
        origin: UiPoint,
        size: (f32, f32),
        current: UiPoint,
        moved: bool,
    },
}

/// Marker component for windows currently owned by a dock leaf.
///
/// While present, the floating-window widget leaves visibility to the dock
/// (and to the tab strip) instead of re-showing the window from its `open`
/// flag every frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct UiDocked;

/// Marker for windows that are part of a multi-window tab group.
///
/// Their title is already shown by the dock tab strip, so the floating-window
/// widget suppresses its own title bar for them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct UiDockTabbed;

/// Mutable docking state stored as an ECS resource.
#[derive(Clone, Debug)]
pub struct UiDockState {
    /// Enables docking and viewport publishing. Disabled by default so
    /// applications that only use floating windows keep the full-window scene
    /// fast path and do not get implicit drop targets.
    pub enabled: bool,
    /// Current dock layout tree and settings.
    pub layout: UiDockLayout,
    /// Root UI node whose view defines the dock bounds. Defaults to the largest
    /// root when unset.
    pub host: Option<UiId>,
    /// Storage path for the serialized layout.
    pub persist_path: Option<String>,
    /// Logical inset at the top of the host, reserved before the dock tree lays
    /// out. Editor chrome uses this for a full-width toolbar that sits above
    /// every panel instead of overlapping them.
    pub top_inset: f32,
    /// Enables the floating viewport window when the viewport is undocked.
    pub floating_viewport: bool,
    /// Modifiers that keep a window floating while a drag is released. All four
    /// are enabled by default; clear entries to reserve a modifier for the
    /// application.
    pub no_dock_modifiers: UiModifiers,
    /// Published logical viewport rectangle for the scene.
    pub viewport: UiViewportRect,
    /// Laid-out regions from the most recent dock pass.
    pub regions: UiDockRegions,
    saved_viewport: Option<UiDockViewportPlacement>,
    last_viewport_mode: Option<UiViewportMode>,
    floating_rect_applied: bool,
    layout_dirty: bool,
    /// Set for the frame by [`interact`] when a no-dock modifier is held.
    suppress_dock: bool,
    drag: Option<DockDrag>,
    tab_drag: Option<TabDrag>,
    strips: HashMap<String, Entity>,
    /// Windows explicitly closed through a tab strip during the last
    /// [`interact`] call. Applications with their own panel state consume this
    /// to keep their toggles in sync.
    closed: Vec<UiId>,
    /// Windows registered as permanently non-dockable. Unlike layout locks,
    /// this is not persisted and does not expose a title-bar lock toggle.
    non_dockable: Vec<UiId>,
}

impl Default for UiDockState {
    fn default() -> Self {
        Self {
            enabled: false,
            layout: UiDockLayout::default(),
            host: None,
            persist_path: None,
            top_inset: 0.0,
            floating_viewport: false,
            no_dock_modifiers: UiModifiers {
                shift: true,
                ctrl: true,
                alt: true,
                super_key: true,
            },
            viewport: UiViewportRect::default(),
            regions: UiDockRegions::default(),
            saved_viewport: None,
            last_viewport_mode: None,
            floating_rect_applied: false,
            layout_dirty: false,
            suppress_dock: false,
            drag: None,
            tab_drag: None,
            strips: HashMap::new(),
            closed: Vec::new(),
            non_dockable: Vec::new(),
        }
    }
}

impl UiDockState {
    /// Creates enabled dock state with the given layout.
    pub fn new(layout: UiDockLayout) -> Self {
        Self {
            enabled: true,
            layout,
            ..Default::default()
        }
    }

    /// Whether the held modifiers ask the dock to keep windows floating.
    pub fn dock_suppressed(&self, modifiers: UiModifiers) -> bool {
        let mask = self.no_dock_modifiers;
        (mask.shift && modifiers.shift)
            || (mask.ctrl && modifiers.ctrl)
            || (mask.alt && modifiers.alt)
            || (mask.super_key && modifiers.super_key)
    }

    /// Marks or unmarks `window` as permanently non-dockable.
    ///
    /// Non-dockable windows never advertise or accept dock drops and do not
    /// show the title-bar dock-lock toggle. Unlike layout locks they are not
    /// persisted as part of the dock layout.
    pub fn set_non_dockable(&mut self, window: UiId, non_dockable: bool) -> bool {
        let present = self.non_dockable.contains(&window);
        if non_dockable {
            if present {
                return false;
            }
            self.non_dockable.push(window);
        } else if let Some(index) = self.non_dockable.iter().position(|id| *id == window) {
            self.non_dockable.remove(index);
        } else {
            return false;
        }
        true
    }

    /// Whether `window` was marked non-dockable.
    pub fn is_non_dockable(&self, window: &UiId) -> bool {
        self.non_dockable.contains(window)
    }

    /// Whether `window` is pinned to stay floating.
    pub fn dock_locked(&self, window: &UiId) -> bool {
        self.layout.is_locked(window) || self.is_non_dockable(window)
    }

    /// Windows closed through a tab strip during the last [`interact`] call.
    ///
    /// The list is cleared at the start of the next interaction pass.
    /// Applications that own panel visibility flags can use it to turn those
    /// panels off instead of letting the closed window float back in.
    pub fn closed_windows(&self) -> &[UiId] {
        &self.closed
    }

    /// Pins or unpins a window. Returns the new locked state.
    pub fn toggle_dock_lock(&mut self, window: &UiId) -> bool {
        let locked = !self.layout.is_locked(window);
        if self.layout.set_locked(window.clone(), locked) {
            self.layout_dirty = true;
        }
        locked
    }

    /// Replaces the layout, normalizes it, and marks it dirty for saving.
    pub fn set_layout(&mut self, layout: UiDockLayout) {
        self.layout = layout;
        self.layout.normalize();
        self.layout_dirty = true;
    }

    /// Whether the scene/game viewport should be drawn.
    ///
    /// With docking disabled the scene keeps the full-window fast path, so the
    /// answer is `true`. With docking enabled the viewport must be an active
    /// dock tab or the floating window.
    pub fn viewport_visible(&self) -> bool {
        if !self.enabled {
            return true;
        }
        match self.layout.viewport_mode {
            UiViewportMode::Docked => self.regions.viewport.is_some(),
            UiViewportMode::Floating { .. } => true,
            UiViewportMode::Closed => false,
        }
    }

    /// Whether the viewport is currently shown in the floating window.
    pub fn viewport_floating(&self) -> bool {
        matches!(self.layout.viewport_mode, UiViewportMode::Floating { .. })
    }

    /// Whether the viewport is open, regardless of the current frame's layout.
    pub fn viewport_open(&self) -> bool {
        match self.layout.viewport_mode {
            UiViewportMode::Docked => self.layout.has_viewport(),
            UiViewportMode::Floating { .. } => true,
            UiViewportMode::Closed => false,
        }
    }

    /// Closes the viewport from either mode.
    pub fn close_viewport(&mut self) {
        match self.layout.viewport_mode {
            UiViewportMode::Docked | UiViewportMode::Floating { .. } => {
                self.last_viewport_mode = Some(self.layout.viewport_mode);
            }
            UiViewportMode::Closed => {}
        }
        if let Some(placement) = self.layout.close_viewport() {
            self.saved_viewport = Some(placement);
        }
        self.viewport = UiViewportRect::default();
        self.layout_dirty = true;
    }

    /// Reopens the viewport in its previous mode.
    pub fn open_viewport(&mut self) {
        match self.layout.viewport_mode {
            UiViewportMode::Docked => {
                if !self.layout.has_viewport() {
                    let placement =
                        self.saved_viewport
                            .clone()
                            .unwrap_or(UiDockViewportPlacement {
                                anchor: None,
                                side: UiDockSide::Right,
                            });
                    if self.layout.restore_viewport(&placement).is_ok() {
                        self.saved_viewport = None;
                    }
                } else if let Some(window) = self
                    .regions
                    .leaves
                    .iter()
                    .find(|leaf| leaf.viewport_active)
                    .and_then(|leaf| leaf.active_window().cloned())
                {
                    self.layout.focus_window(&window);
                }
            }
            UiViewportMode::Floating { .. } => {
                // The floating window is shown by `apply`.
            }
            UiViewportMode::Closed => {
                if self.floating_viewport
                    && let Some(UiViewportMode::Floating { rect }) = self.last_viewport_mode
                {
                    self.layout.viewport_mode = UiViewportMode::Floating { rect };
                    self.floating_rect_applied = false;
                } else {
                    let placement =
                        self.saved_viewport
                            .clone()
                            .unwrap_or(UiDockViewportPlacement {
                                anchor: None,
                                side: UiDockSide::Right,
                            });
                    if self.layout.restore_viewport(&placement).is_ok() {
                        self.saved_viewport = None;
                    }
                }
            }
        }
        self.layout_dirty = true;
    }

    /// Toggles the viewport between open and closed.
    pub fn toggle_viewport(&mut self) {
        let visible = match self.layout.viewport_mode {
            UiViewportMode::Docked => self.layout.has_viewport(),
            UiViewportMode::Floating { .. } => true,
            UiViewportMode::Closed => false,
        };
        if visible {
            self.close_viewport();
        } else {
            self.open_viewport();
        }
    }

    /// Moves the viewport into the floating window.
    pub fn float_viewport(&mut self, rect: UiRect) {
        if let Some(placement) = self.layout.float_viewport(rect) {
            self.saved_viewport = Some(placement);
        }
        self.floating_rect_applied = false;
        self.layout_dirty = true;
    }

    /// Docks the floating viewport at `path`.
    pub fn dock_floating_viewport(&mut self, path: &[usize], side: UiDockSide) -> bool {
        if self.layout.dock_floating_viewport(path, side).is_ok() {
            self.floating_rect_applied = false;
            self.layout_dirty = true;
            return true;
        }
        false
    }

    /// Docks the viewport back at its saved placement.
    pub fn dock_viewport(&mut self) {
        let placement = self
            .saved_viewport
            .clone()
            .unwrap_or(UiDockViewportPlacement {
                anchor: None,
                side: UiDockSide::Right,
            });
        if self.layout.restore_viewport(&placement).is_ok() {
            self.saved_viewport = None;
        }
        self.floating_rect_applied = false;
        self.layout_dirty = true;
    }

    /// Toggles between the docked/free and floating viewport.
    pub fn toggle_floating_viewport(&mut self, rect: UiRect) {
        if matches!(self.layout.viewport_mode, UiViewportMode::Floating { .. }) {
            self.dock_viewport();
        } else {
            self.float_viewport(rect);
        }
    }

    /// Title and reserved ID of the floating viewport window.
    pub fn floating_viewport_window(&self) -> Option<UiId> {
        (self.floating_viewport && self.enabled).then(|| UiId::from(FLOATING_VIEWPORT_WINDOW))
    }

    /// Window currently following the pointer through a dock drag.
    pub(crate) fn dragged_window(&self) -> Option<&UiId> {
        match &self.drag {
            Some(DockDrag::Window { window, .. }) => Some(window),
            _ => self.tab_drag.as_ref().map(|tab| &tab.window),
        }
    }

    /// Loads layout state from serialized text in `format`.
    pub fn load_from_source(&mut self, source: &str, format: DocumentFormat) -> Result<(), String> {
        self.layout = UiDockLayout::from_source(source, format)?;
        self.layout_dirty = true;
        Ok(())
    }

    /// Loads layout state from RON.
    pub fn load_from_ron(&mut self, source: &str) -> Result<(), String> {
        self.load_from_source(source, DocumentFormat::Ron)
    }

    /// Serializes the current layout in `format`.
    pub fn to_source(&self, format: DocumentFormat) -> Result<String, String> {
        self.layout.to_source(format)
    }

    /// Serializes the current layout as canonical RON.
    pub fn to_ron(&self) -> Result<String, String> {
        self.to_source(DocumentFormat::Ron)
    }

    /// Restores a persisted layout from storage, falling back to the default.
    pub fn restore(&mut self, path: &str) {
        self.enabled = true;
        self.persist_path = Some(path.to_string());
        let Ok(manager) = ignit_file_manager::FileManager::global() else {
            return;
        };
        let Ok(source) = manager.read_to_string(path) else {
            return;
        };
        if let Ok(layout) = UiDockLayout::from_source(&source, DocumentFormat::from_path(path)) {
            self.layout = layout;
            self.layout_dirty = true;
        }
    }

    /// Writes the current layout when it changed since the last save.
    pub fn save_if_dirty(&mut self) {
        if !self.layout_dirty {
            return;
        }
        let Some(path) = self.persist_path.clone() else {
            self.layout_dirty = false;
            return;
        };
        let Ok(source) = self.layout.to_source(DocumentFormat::from_path(&path)) else {
            return;
        };
        if let Ok(manager) = ignit_file_manager::FileManager::global()
            && manager.write_bytes(&path, source.as_bytes()).is_ok()
        {
            self.layout_dirty = false;
        }
    }

    /// Docks `window` at `path` on `side`, routing the viewport through floating docking.
    pub fn dock(&mut self, window: UiId, path: &[usize], side: UiDockSide) {
        if is_viewport_window(&window) {
            self.dock_floating_viewport(path, side);
            return;
        }
        if self.layout.dock_window(window.clone(), path, side).is_ok() {
            self.layout_dirty = true;
        }
    }

    /// Undocks `window`, closing the viewport when it is the viewport window.
    pub fn undock(&mut self, window: &UiId) {
        if is_viewport_window(window) {
            self.close_viewport();
            return;
        }
        if self.layout.undock(window) {
            self.layout_dirty = true;
        }
    }
}

/// Ensures the docking resources exist.
pub fn init(world: &mut World) {
    if world.get_resource::<UiViewportRect>().is_none() {
        world.insert_resource(UiViewportRect::default());
    }
    if world.get_resource::<UiDockState>().is_none() {
        world.insert_resource(UiDockState::default());
    }
}

fn host_view_rect(world: &World, state: &UiDockState) -> Option<UiRect> {
    let forest = world.get_resource::<UiForest>()?;
    let views = world.get_component_store::<UiView>()?;
    if let Some(host) = &state.host
        && let Some(entity) = forest.find(host)
        && let Some(view) = views.get_component(entity.index)
    {
        return Some(UiRect::new(
            view.offset.x,
            view.offset.y,
            view.size.width,
            view.size.height,
        ));
    }
    forest
        .roots()
        .iter()
        .filter_map(|entity| {
            views
                .get_component(entity.index)
                .map(|view| (*entity, view))
        })
        .max_by(|(_, a), (_, b)| {
            (a.size.width * a.size.height).total_cmp(&(b.size.width * b.size.height))
        })
        .map(|(_, view)| {
            UiRect::new(
                view.offset.x,
                view.offset.y,
                view.size.width,
                view.size.height,
            )
        })
}

/// Dock bounds after reserving the host's top inset.
fn dock_bounds(world: &World, state: &UiDockState) -> Option<UiRect> {
    let bounds = host_view_rect(world, state)?;
    Some(if state.top_inset > 0.0 {
        UiRect::new(
            bounds.x,
            bounds.y + state.top_inset,
            bounds.width,
            (bounds.height - state.top_inset).max(1.0),
        )
    } else {
        bounds
    })
}

fn window_title(world: &World, id: &UiId) -> String {
    if is_viewport_window(id) {
        return "Viewport".to_string();
    }
    let Some(entity) = world
        .get_resource::<UiForest>()
        .and_then(|forest| forest.find(id))
    else {
        return id.to_string();
    };
    let title = world
        .get_component_store::<UiWidget>()
        .and_then(|store| {
            store
                .get_component(entity.index)
                .map(|widget| match &widget.spec {
                    UiWidgetSpec::FloatingWindow { title, .. } => Some(title.clone()),
                    _ => None,
                })
        })
        .flatten();
    title.unwrap_or_else(|| id.to_string())
}

fn ensure_strip(
    world: &mut World,
    host: Entity,
    key: &str,
    rect: UiRect,
    tabs: &[UiId],
    active: usize,
) -> Entity {
    let strip_id: UiId = format!("__dock_tabs:{key}").into();
    let existing = world
        .get_resource::<UiForest>()
        .and_then(|forest| forest.find(&strip_id));
    let created = existing.is_none();
    let entity = existing.unwrap_or_else(|| {
        let entity = world.spawn_entity();
        let mut node = UiNode::new(strip_id.clone());
        node.parent = Some(host);
        world
            .attach_component(&entity, node)
            .expect("dock strip entity");
        world
            .attach_component(
                &entity,
                UiLayout::default().absolute().inset(UiEdges {
                    left: UiDimension::Length(rect.x),
                    right: UiDimension::Auto,
                    top: UiDimension::Length(rect.y),
                    bottom: UiDimension::Auto,
                }),
            )
            .expect("dock strip entity");
        world
            .attach_component(
                &entity,
                UiStyle::default().background(UiColor::token("surface")),
            )
            .expect("dock strip entity");
        world
            .attach_component(&entity, UiDirty::ALL)
            .expect("dock strip entity");
        world
            .attach_component(&entity, UiInteraction::default())
            .expect("dock strip entity");
        world
            .attach_component(&entity, UiWidget::new(UiWidgetSpec::Divider))
            .expect("dock strip entity");
        if let Some(mut forest) = world.get_resource_mut::<UiForest>() {
            forest.insert(strip_id.clone(), entity);
        }
        if let Some(store) = world.get_component_store_mut::<UiNode>()
            && let Some(parent) = store.get_mut_store().get_component_mut(host.index)
            && !parent.children.contains(&entity)
        {
            parent.children.push(entity);
        }
        entity
    });

    let has_strip_marker = world
        .get_component_store::<UiDockStrip>()
        .is_some_and(|store| store.get_component(entity.index).is_some());
    if !has_strip_marker {
        let _ = world.attach_component(&entity, UiDockStrip);
    }

    let titles: Vec<String> = tabs.iter().map(|id| window_title(world, id)).collect();
    let widget = UiWidgetSpec::Tabs {
        tabs: titles,
        active: active.min(tabs.len().saturating_sub(1)),
        contents: tabs.to_vec(),
    };
    let mut changed = created;
    if let Some(store) = world.get_component_store_mut::<UiWidget>()
        && let Some(current) = store.get_mut_store().get_component_mut(entity.index)
        && (current.spec != widget || current.raise != 10_000)
    {
        current.spec = widget;
        current.raise = 10_000;
        changed = true;
    }
    let layout = UiLayout::default()
        .absolute()
        .inset(UiEdges {
            left: UiDimension::Length(rect.x),
            right: UiDimension::Auto,
            top: UiDimension::Length(rect.y),
            bottom: UiDimension::Auto,
        })
        .size(rect.width, TAB_STRIP_HEIGHT)
        .padding_edges(UiEdges {
            left: crate::layout::UiLengthPercentage::Length(8.0),
            right: crate::layout::UiLengthPercentage::Length(8.0),
            top: crate::layout::UiLengthPercentage::Zero,
            bottom: crate::layout::UiLengthPercentage::Zero,
        });
    let layout_changed = world
        .get_component_store::<UiLayout>()
        .and_then(|store| {
            store.get_component(entity.index).map(|current| {
                current.inset.left != layout.inset.left
                    || current.inset.top != layout.inset.top
                    || current.width != layout.width
                    || current.height != layout.height
                    || current.padding != layout.padding
            })
        })
        .unwrap_or(true);
    if layout_changed {
        let _ = world.attach_component(&entity, layout);
        changed = true;
    }
    if changed {
        mark_dirty(world, entity, UiDirty::LAYOUT | UiDirty::PAINT);
    }
    entity
}

fn apply_window_layout(world: &mut World, id: &UiId, rect: UiRect, skip: Option<&UiId>) {
    if skip == Some(id) {
        return;
    }
    let Some(entity) = world
        .get_resource::<UiForest>()
        .and_then(|forest| forest.find(id))
    else {
        return;
    };
    let unchanged = world
        .get_component_store::<UiLayout>()
        .and_then(|store| {
            store.get_component(entity.index).map(|layout| {
                layout.position == crate::layout::UiPosition::Absolute
                    && layout.inset.left == UiDimension::Length(rect.x)
                    && layout.inset.top == UiDimension::Length(rect.y)
                    && layout.width == UiDimension::Length(rect.width)
                    && layout.height == UiDimension::Length(rect.height)
            })
        })
        .unwrap_or(false);
    if unchanged {
        return;
    }
    let layout = UiLayout::default()
        .absolute()
        .inset(UiEdges {
            left: UiDimension::Length(rect.x),
            right: UiDimension::Auto,
            top: UiDimension::Length(rect.y),
            bottom: UiDimension::Auto,
        })
        .size(rect.width, rect.height);
    let _ = world.attach_component(&entity, layout);
    mark_dirty(world, entity, UiDirty::LAYOUT);
}

fn set_window_visible(world: &mut World, entity: Entity, visible: bool) {
    let Some(mut style) = world
        .get_component_store::<UiStyle>()
        .and_then(|store| store.get_component(entity.index).cloned())
    else {
        return;
    };
    if style.visible == Some(visible) {
        return;
    }
    style.visible = Some(visible);
    let _ = world.attach_component(&entity, style);
    mark_dirty(world, entity, UiDirty::LAYOUT | UiDirty::PAINT);
}

fn mark_dirty(world: &mut World, entity: Entity, dirty: UiDirty) {
    if let Some(store) = world.get_component_store_mut::<UiDirty>() {
        let store = store.get_mut_store();
        let next = store
            .get_component(entity.index)
            .copied()
            .unwrap_or_default()
            | dirty;
        store.attach(entity.index, next);
    }
}

/// Creates or updates the dock-owned floating viewport window.
fn sync_floating_viewport_window(world: &mut World, host: Entity) {
    let (enabled, mode, rect_applied) = {
        let Some(state) = world.get_resource::<UiDockState>() else {
            return;
        };
        (
            state.floating_viewport,
            state.layout.viewport_mode,
            state.floating_rect_applied,
        )
    };
    if !enabled {
        return;
    }
    let window_id: UiId = FLOATING_VIEWPORT_WINDOW.into();
    let existing = world
        .get_resource::<UiForest>()
        .and_then(|forest| forest.find(&window_id));
    if !matches!(mode, UiViewportMode::Floating { .. }) {
        if let Some(entity) = existing {
            set_floating_open(world, entity, false);
        }
        return;
    }
    let entity = existing.unwrap_or_else(|| {
        let window = world.spawn_entity();
        let mut node = UiNode::new(window_id.clone());
        node.parent = Some(host);
        world
            .attach_component(&window, node)
            .expect("floating viewport window");
        world
            .attach_component(
                &window,
                UiLayout::default()
                    .absolute()
                    .size(720.0, 480.0)
                    .inset(UiEdges {
                        left: UiDimension::Length(0.0),
                        right: UiDimension::Auto,
                        top: UiDimension::Length(0.0),
                        bottom: UiDimension::Auto,
                    }),
            )
            .expect("floating viewport window");
        world
            .attach_component(
                &window,
                UiStyle::default()
                    .class("panel")
                    .radius(8.0)
                    .background(UiColor::token("surface")),
            )
            .expect("floating viewport window");
        world
            .attach_component(&window, UiDirty::ALL)
            .expect("floating viewport window");
        world
            .attach_component(&window, UiInteraction::default())
            .expect("floating viewport window");
        world
            .attach_component(
                &window,
                UiWidget::new(UiWidgetSpec::FloatingWindow {
                    title: "Viewport".to_string(),
                    open: true,
                }),
            )
            .expect("floating viewport window");
        let body = world.spawn_entity();
        let body_id: UiId = FLOATING_VIEWPORT_BODY.into();
        let mut body_node = UiNode::new(body_id.clone());
        body_node.parent = Some(window);
        world
            .attach_component(&body, body_node)
            .expect("floating viewport body");
        world
            .attach_component(
                &body,
                UiLayout::default().absolute().inset(UiEdges {
                    left: UiDimension::Length(0.0),
                    right: UiDimension::Length(0.0),
                    top: UiDimension::Length(FLOATING_WINDOW_TITLE_HEIGHT),
                    bottom: UiDimension::Length(0.0),
                }),
            )
            .expect("floating viewport body");
        let style = UiStyle {
            image: Some(UiImageStyle::default()),
            ..Default::default()
        };
        world
            .attach_component(&body, style)
            .expect("floating viewport body");
        world
            .attach_component(&body, UiImage::new(SCENE_VIEWPORT_TEXTURE))
            .expect("floating viewport body");
        world
            .attach_component(&body, UiDirty::ALL)
            .expect("floating viewport body");
        world
            .attach_component(
                &body,
                UiInteraction {
                    disabled: true,
                    ..Default::default()
                },
            )
            .expect("floating viewport body");
        if let Some(mut forest) = world.get_resource_mut::<UiForest>() {
            forest.insert(window_id.clone(), window);
            forest.insert(body_id, body);
        }
        if let Some(store) = world.get_component_store_mut::<UiNode>() {
            let store = store.get_mut_store();
            if let Some(parent) = store.get_component_mut(host.index)
                && !parent.children.contains(&window)
            {
                parent.children.push(window);
            }
            if let Some(window_node) = store.get_component_mut(window.index)
                && !window_node.children.contains(&body)
            {
                window_node.children.push(body);
            }
        }
        window
    });
    set_floating_open(world, entity, true);
    if !rect_applied
        && let UiViewportMode::Floating { rect } = mode
        && rect.width > 0.0
        && rect.height > 0.0
    {
        apply_window_layout(world, &window_id, rect, None);
        if let Some(mut state) = world.get_resource_mut::<UiDockState>() {
            state.floating_rect_applied = true;
        }
    }
}

fn set_floating_open(world: &mut World, entity: Entity, open: bool) {
    if let Some(store) = world.get_component_store_mut::<UiWidget>()
        && let Some(widget) = store.get_mut_store().get_component_mut(entity.index)
        && let UiWidgetSpec::FloatingWindow { open: current, .. } = &mut widget.spec
        && *current != open
    {
        *current = open;
    }
}

/// Publishes the floating viewport rectangle after layout.
///
/// The dock applies before layout, so the floating body's computed rectangle is
/// only available after `ignit_ui::update` has laid the UI out. Callers invoke
/// this from the UI update system, before the scene viewport is published.
pub fn publish_floating_viewport(world: &mut World) {
    init(world);
    let mode = {
        let Some(state) = world.get_resource::<UiDockState>() else {
            return;
        };
        if !state.enabled {
            return;
        }
        state.layout.viewport_mode
    };
    if matches!(mode, UiViewportMode::Floating { .. })
        && !world
            .get_resource::<UiDockState>()
            .is_some_and(|state| state.floating_viewport)
    {
        let viewport = {
            let Some(mut state) = world.get_resource_mut::<UiDockState>() else {
                return;
            };
            state.layout.viewport_mode = UiViewportMode::Closed;
            state.layout_dirty = true;
            state.viewport = UiViewportRect::default();
            state.viewport
        };
        world.insert_resource(viewport);
        return;
    }
    match mode {
        UiViewportMode::Floating { .. } => {}
        UiViewportMode::Docked => return,
        UiViewportMode::Closed => {
            let viewport = {
                let Some(mut state) = world.get_resource_mut::<UiDockState>() else {
                    return;
                };
                state.viewport = UiViewportRect::default();
                state.viewport
            };
            world.insert_resource(viewport);
            return;
        }
    }

    let window_id: UiId = FLOATING_VIEWPORT_WINDOW.into();
    let body_id: UiId = FLOATING_VIEWPORT_BODY.into();
    let rects = {
        let forest = world.get_resource::<UiForest>();
        let computed = world.get_component_store::<crate::node::UiComputed>();
        let (Some(forest), Some(computed)) = (forest, computed) else {
            return;
        };
        let Some(window) = forest.find(&window_id) else {
            return;
        };
        let Some(body) = forest.find(&body_id) else {
            return;
        };
        let Some(window_rect) = computed.get_component(window.index).map(|c| c.rect) else {
            return;
        };
        let Some(body_rect) = computed.get_component(body.index).map(|c| c.rect) else {
            return;
        };
        let visible = computed
            .get_component(window.index)
            .is_some_and(|computed| computed.visible);
        (window_rect, body_rect, visible)
    };
    let (window_rect, body_rect, visible) = rects;
    let interacting = world
        .get_resource::<UiInputState>()
        .is_some_and(|input| input.primary_down);
    let viewport = {
        let Some(mut state) = world.get_resource_mut::<UiDockState>() else {
            return;
        };
        state.viewport = if visible {
            UiViewportRect::from_rect(body_rect)
        } else {
            UiViewportRect::default()
        };
        if !interacting {
            let same = matches!(
                state.layout.viewport_mode,
                UiViewportMode::Floating { rect } if rect == window_rect
            );
            if !same {
                state.layout.viewport_mode = UiViewportMode::Floating { rect: window_rect };
                state.layout_dirty = true;
            }
        }
        state.viewport
    };
    world.insert_resource(viewport);
}

/// Recomputes the dock regions, positions docked windows, builds tab strips,
/// and publishes [`UiViewportRect`].
///
/// Call before style resolution and layout in the UI phase.
pub fn apply(world: &mut World) {
    init(world);
    if !world
        .get_resource::<UiDockState>()
        .is_some_and(|state| state.enabled)
    {
        return;
    }
    let Some(bounds) = world
        .get_resource::<UiDockState>()
        .and_then(|state| dock_bounds(world, &state))
    else {
        return;
    };
    let Some(host) = world.get_resource::<UiDockState>().and_then(|state| {
        state
            .host
            .as_ref()
            .and_then(|id| world.get_resource::<UiForest>()?.find(id))
            .or_else(|| {
                world
                    .get_resource::<UiForest>()?
                    .roots()
                    .iter()
                    .copied()
                    .max_by_key(|entity| {
                        world
                            .get_component_store::<UiView>()
                            .and_then(|store| {
                                store
                                    .get_component(entity.index)
                                    .map(|view| (view.size.width * view.size.height) as i64)
                            })
                            .unwrap_or(0)
                    })
            })
    }) else {
        return;
    };

    sync_floating_viewport_window(world, host);

    let (regions, skip_window, strips_to_remove) = {
        let Some(state) = world.get_resource::<UiDockState>() else {
            return;
        };
        let regions = state.layout.regions(bounds);
        let skip = match &state.drag {
            Some(DockDrag::Window { window, .. }) => Some(window.clone()),
            _ => None,
        };
        let wanted: HashSet<String> = regions
            .leaves
            .iter()
            .filter(|leaf| leaf.tabs.len() > 1 || leaf.is_viewport)
            .map(|leaf| path_key(&leaf.path))
            .collect();
        let stale = state
            .strips
            .keys()
            .filter(|key| !wanted.contains(*key))
            .cloned()
            .collect::<Vec<_>>();
        (regions, skip, stale)
    };

    // Remove tab strips that no longer exist.
    for key in strips_to_remove {
        let entity = world
            .get_resource_mut::<UiDockState>()
            .and_then(|mut state| state.strips.remove(&key));
        if let Some(entity) = entity {
            if let Some(mut forest) = world.get_resource_mut::<UiForest>() {
                forest.remove_entity(entity);
            }
            if let Some(store) = world.get_component_store_mut::<UiNode>()
                && let Some(parent) = store.get_mut_store().get_component_mut(host.index)
            {
                parent.children.retain(|child| *child != entity);
            }
            world.despawn_entity(&entity);
        }
    }

    for leaf in &regions.leaves {
        let has_tabs = leaf.tabs.len() > 1 || leaf.is_viewport;
        let panel_rect = if has_tabs {
            UiRect::new(
                leaf.rect.x,
                leaf.rect.y + TAB_STRIP_HEIGHT,
                leaf.rect.width,
                (leaf.rect.height - TAB_STRIP_HEIGHT).max(0.0),
            )
        } else {
            leaf.rect
        };

        if has_tabs {
            let strip_rect =
                UiRect::new(leaf.rect.x, leaf.rect.y, leaf.rect.width, TAB_STRIP_HEIGHT);
            let key = path_key(&leaf.path);
            let entity = ensure_strip(world, host, &key, strip_rect, &leaf.tabs, leaf.active);
            if let Some(mut state) = world.get_resource_mut::<UiDockState>() {
                state.strips.insert(key, entity);
            }
        }

        for (index, window) in leaf.tabs.iter().enumerate() {
            if is_viewport_window(window) {
                continue;
            }
            let rect = if leaf.tabs.len() > 1 {
                panel_rect
            } else {
                leaf.rect
            };
            if let Some(entity) = world
                .get_resource::<UiForest>()
                .and_then(|forest| forest.find(window))
            {
                let _ = world.attach_component(&entity, UiDocked);
                if has_tabs {
                    let _ = world.attach_component(&entity, UiDockTabbed);
                } else {
                    let _ = world.detach_component::<UiDockTabbed>(&entity);
                }
                set_floating_open(world, entity, true);
                if leaf.tabs.len() == 1 {
                    set_window_visible(world, entity, true);
                }
            }
            // Visibility is handled by the Tabs widget for tab groups. A lone
            // docked window keeps its own open state.
            let _ = index;
            apply_window_layout(world, window, rect, skip_window.as_ref());
        }
    }

    // A dragged window follows the pointer instead of staying pinned to its
    // previous dock slot.
    let dragged = world
        .get_resource::<UiDockState>()
        .and_then(|state| match &state.drag {
            Some(DockDrag::Window {
                window,
                start,
                origin,
                size,
                current,
                moved: true,
            }) => Some((
                window.clone(),
                UiRect::new(
                    origin.x + (current.x - start.x),
                    origin.y + (current.y - start.y),
                    size.0,
                    size.1,
                ),
            )),
            _ => None,
        });
    let dragged_hint = dragged.clone();
    if let Some((window, rect)) = dragged {
        if let Some(entity) = world
            .get_resource::<UiForest>()
            .and_then(|forest| forest.find(&window))
        {
            set_window_visible(world, entity, true);
        }
        apply_window_layout(world, &window, rect, None);
    }

    // Highlight the region a dragged window or tab would dock into. Floating
    // windows own the points above them, so the hint always matches the drop
    // the release resolves. With no target, outline the dragged window so the
    // drop-out zone is still visible.
    let overlay = world.get_resource::<UiDockState>().and_then(|state| {
        if state.suppress_dock {
            return None;
        }
        let (point, window) = match &state.drag {
            Some(DockDrag::Window {
                window,
                current,
                moved: true,
                ..
            }) => (*current, window.clone()),
            _ => match &state.tab_drag {
                Some(tab) if tab.moved => (tab.current, tab.window.clone()),
                _ => return None,
            },
        };
        if state.dock_locked(&window) {
            return None;
        }
        let target = drop_target(world, &regions, bounds, point, &window);
        match drop_rect(&target, &regions, bounds) {
            Some(rect) => Some(DropHint {
                rect,
                floating: false,
            }),
            None => dragged_hint
                .filter(|(id, _)| *id == window)
                .map(|(_, rect)| rect)
                .or_else(|| window_paint_rect(world, &window))
                .map(|rect| DropHint {
                    rect,
                    floating: true,
                }),
        }
    });
    update_drop_overlay(world, host, overlay);

    let docked: HashSet<UiId> = regions
        .leaves
        .iter()
        .flat_map(|leaf| leaf.tabs.iter().cloned())
        .filter(|window| !is_viewport_window(window))
        .collect();
    let tabbed: HashSet<UiId> = regions
        .leaves
        .iter()
        .filter(|leaf| leaf.tabs.len() > 1)
        .flat_map(|leaf| leaf.tabs.iter().cloned())
        .filter(|window| !is_viewport_window(window))
        .collect();
    let stale_docked: Vec<Entity> =
        if let Some(docked_store) = world.get_component_store::<UiDocked>() {
            let nodes = world.get_component_store::<UiNode>();
            world
                .entities()
                .filter(|entity| docked_store.get_component(entity.index).is_some())
                .filter(|entity| {
                    nodes
                        .as_ref()
                        .and_then(|store| store.get_component(entity.index))
                        .is_none_or(|node| !docked.contains(&node.id))
                })
                .collect()
        } else {
            Vec::new()
        };
    for entity in stale_docked {
        let _ = world.detach_component::<UiDocked>(&entity);
    }

    let stale_tabbed: Vec<Entity> =
        if let Some(tabbed_store) = world.get_component_store::<UiDockTabbed>() {
            let nodes = world.get_component_store::<UiNode>();
            world
                .entities()
                .filter(|entity| tabbed_store.get_component(entity.index).is_some())
                .filter(|entity| {
                    nodes
                        .as_ref()
                        .and_then(|store| store.get_component(entity.index))
                        .is_none_or(|node| !tabbed.contains(&node.id))
                })
                .collect()
        } else {
            Vec::new()
        };
    for entity in stale_tabbed {
        let _ = world.detach_component::<UiDockTabbed>(&entity);
    }

    if let Some(mut state) = world.get_resource_mut::<UiDockState>() {
        let mode = state.layout.viewport_mode;
        match mode {
            UiViewportMode::Docked => {
                state.viewport = regions
                    .viewport
                    .map(UiViewportRect::from_rect)
                    .unwrap_or_default();
            }
            UiViewportMode::Floating { .. } => {
                // `publish_floating_viewport` runs after layout and owns the
                // floating rectangle, so keep the last published value here.
            }
            UiViewportMode::Closed => {
                state.viewport = UiViewportRect::default();
            }
        }
        state.regions = regions;
    }
    if let Some(viewport) = world
        .get_resource::<UiDockState>()
        .map(|state| state.viewport)
    {
        world.insert_resource(viewport);
    }
    if !world
        .get_resource::<UiDockState>()
        .is_some_and(|state| state.drag.is_some())
        && let Some(mut state) = world.get_resource_mut::<UiDockState>()
    {
        state.save_if_dirty();
    }
}

/// Copies tab-strip selection back into the dock tree.
///
/// The `Tabs` widget owns the live active index while the user interacts with
/// the strip; the dock tree must learn about it before the next layout or it
/// will snap the strip back to the previous tab.
pub fn sync_active_from_strips(world: &mut World) {
    let changes: Vec<(Vec<usize>, usize)> = {
        let Some(state) = world.get_resource::<UiDockState>() else {
            return;
        };
        let Some(widgets) = world.get_component_store::<UiWidget>() else {
            return;
        };
        state
            .strips
            .iter()
            .filter_map(|(key, entity)| {
                let widget = widgets.get_component(entity.index)?;
                match &widget.spec {
                    UiWidgetSpec::Tabs { active, .. } => Some((parse_path_key(key)?, *active)),
                    _ => None,
                }
            })
            .collect()
    };
    if changes.is_empty() {
        return;
    }
    if let Some(mut state) = world.get_resource_mut::<UiDockState>() {
        let mut changed = false;
        for (path, active) in changes {
            changed |= state.layout.set_active(&path, active);
        }
        if changed {
            state.layout_dirty = true;
        }
    }
}

fn parse_path_key(key: &str) -> Option<Vec<usize>> {
    if key == "root" {
        return Some(Vec::new());
    }
    key.split('.')
        .map(|part| part.parse::<usize>().ok())
        .collect()
}

fn path_key(path: &[usize]) -> String {
    if path.is_empty() {
        "root".to_string()
    } else {
        path.iter()
            .map(|branch| branch.to_string())
            .collect::<Vec<_>>()
            .join(".")
    }
}

/// Topmost floating or docked window, popup, menu, or dock strip under `point`.
///
/// Editors use this to keep canvas/scene input from acting through UI that
/// overlaps the viewport, including open dropdown lists and menu popups whose
/// nodes are not floating windows.
pub fn window_at(world: &World, point: UiPoint) -> Option<UiId> {
    let skip_floating = world.get_resource::<UiDockState>().and_then(|state| {
        state
            .viewport_floating()
            .then_some(UiId::from(FLOATING_VIEWPORT_WINDOW))
    });
    let widgets = world.get_component_store::<UiWidget>()?;
    let computed = world.get_component_store::<crate::node::UiComputed>()?;
    let nodes = world.get_component_store::<UiNode>()?;
    let mut best: Option<(i32, usize, UiId)> = None;
    for entity in world.entities() {
        let Some(widget) = widgets.get_component(entity.index) else {
            continue;
        };
        let blocks_viewport = matches!(
            &widget.spec,
            UiWidgetSpec::FloatingWindow { .. }
                | UiWidgetSpec::Menu { open: true }
                | UiWidgetSpec::Popup { open: true }
                | UiWidgetSpec::Modal { open: true }
                | UiWidgetSpec::Dropdown { open: true, .. }
                | UiWidgetSpec::Tabs { .. }
        );
        if !blocks_viewport {
            continue;
        }
        let Some(rect) = computed.get_component(entity.index) else {
            continue;
        };
        if !rect.is_hit(point) {
            continue;
        }
        let Some(id) = nodes
            .get_component(entity.index)
            .map(|node| node.id.clone())
        else {
            continue;
        };
        if skip_floating.as_ref() == Some(&id) {
            continue;
        }
        let key = (rect.z_index, entity.index);
        if best
            .as_ref()
            .is_none_or(|(z, index, _)| key >= (*z, *index))
        {
            best = Some((key.0, key.1, id));
        }
    }
    best.map(|(_, _, id)| id)
}

/// Topmost floating-window widget under `point`, ignoring `ignore`.
///
/// Ordered by the painted z index, so the answer matches what the user sees
/// when windows overlap.
fn top_floating_at(world: &World, point: UiPoint, ignore: Option<&UiId>) -> Option<(UiId, UiRect)> {
    let widgets = world.get_component_store::<UiWidget>()?;
    let computed = world.get_component_store::<crate::node::UiComputed>()?;
    let nodes = world.get_component_store::<UiNode>()?;
    let mut best: Option<(i32, usize, UiId, UiRect)> = None;
    for entity in world.entities() {
        let Some(widget) = widgets.get_component(entity.index) else {
            continue;
        };
        if !matches!(widget.spec, UiWidgetSpec::FloatingWindow { .. }) {
            continue;
        }
        let Some(rect) = computed.get_component(entity.index) else {
            continue;
        };
        if !rect.is_hit(point) {
            continue;
        }
        let Some(id) = nodes
            .get_component(entity.index)
            .map(|node| node.id.clone())
        else {
            continue;
        };
        if ignore == Some(&id) {
            continue;
        }
        if best
            .as_ref()
            .is_none_or(|(z, index, _, _)| (rect.z_index, entity.index) >= (*z, *index))
        {
            best = Some((rect.z_index, entity.index, id, rect.rect));
        }
    }
    best.map(|(_, _, id, rect)| (id, rect))
}

/// Updates splitter drags, tab drags, tab closing, and dock drops.
///
/// Uses the regions computed by the previous [`apply`] call.
pub fn interact(world: &mut World, input: &UiInputState) {
    init(world);
    if let Some(mut state) = world.get_resource_mut::<UiDockState>() {
        state.closed.clear();
    }
    // A floating window's title-bar close button is not a docking feature;
    // it must keep working when docking is disabled.
    if input.primary_pressed && close_floating_at(world, input.pointer) {
        return;
    }
    if !world
        .get_resource::<UiDockState>()
        .is_some_and(|state| state.enabled)
    {
        return;
    }
    let suppress_dock = world
        .get_resource::<UiDockState>()
        .is_some_and(|state| state.dock_suppressed(input.modifiers));
    if let Some(mut state) = world.get_resource_mut::<UiDockState>() {
        state.suppress_dock = suppress_dock;
    }
    let mut middle_closed = false;
    if input.middle_pressed {
        let hit = world.get_resource::<UiDockState>().and_then(|state| {
            if state.drag.is_some() || state.tab_drag.is_some() {
                return None;
            }
            tab_at(&state, input.pointer)
        });
        if let Some((path, index, window)) = hit {
            close_tab_hit(world, &path, index, &window);
            middle_closed = true;
        }
    }
    if input.primary_pressed && !middle_closed {
        start_interaction(world, input);
    }
    // A grab can end without a release event (focus loss, a platform cursor
    // grab); cancel the interaction instead of leaving it pinned to the
    // pointer and dropping on the next unrelated click.
    if !input.primary_down
        && !input.primary_released
        && world
            .get_resource::<UiDockState>()
            .is_some_and(|state| state.drag.is_some() || state.tab_drag.is_some())
    {
        cancel_interaction(world);
    }
    update_interaction(world, input);
    if input.primary_released {
        finish_interaction(world, input);
    }
}

/// Cursor for the dock splitter currently being dragged, if any.
pub(crate) fn active_splitter_cursor(world: &World) -> Option<UiCursorIcon> {
    let state = world.get_resource::<UiDockState>()?;
    if !state.enabled {
        return None;
    }
    match state.drag {
        Some(DockDrag::Splitter { horizontal, .. }) => Some(splitter_cursor(horizontal)),
        _ => None,
    }
}

/// Cursor for the splitter under `point`.
pub(crate) fn hover_splitter_cursor(world: &World, point: UiPoint) -> Option<UiCursorIcon> {
    let state = world.get_resource::<UiDockState>()?;
    if !state.enabled {
        return None;
    }
    state
        .regions
        .splitters
        .iter()
        .find(|splitter| splitter.rect.contains(point))
        .map(|splitter| splitter_cursor(splitter.axis.is_horizontal()))
}

fn splitter_cursor(horizontal: bool) -> UiCursorIcon {
    if horizontal {
        UiCursorIcon::ResizeHorizontal
    } else {
        UiCursorIcon::ResizeVertical
    }
}

/// Drops a drag that lost its mouse-up without resolving a drop.
fn cancel_interaction(world: &mut World) {
    let (drag, tab_drag) = {
        let Some(mut state) = world.get_resource_mut::<UiDockState>() else {
            return;
        };
        (state.drag.take(), state.tab_drag.take())
    };
    let mut windows = Vec::new();
    if let Some(DockDrag::Window { window, .. }) = drag {
        windows.push(window);
    }
    if let Some(tab) = tab_drag {
        windows.push(tab.window);
    }
    for window in windows {
        clear_widget_drag(world, &window);
    }
}

/// Clears the floating-window movement/resize state for `window`.
fn clear_widget_drag(world: &mut World, window: &UiId) {
    let Some(entity) = world
        .get_resource::<UiForest>()
        .and_then(|forest| forest.find(window))
    else {
        return;
    };
    if let Some(store) = world.get_component_store_mut::<UiWidget>()
        && let Some(widget) = store.get_mut_store().get_component_mut(entity.index)
    {
        widget.dragging = false;
        widget.drag_start = None;
        widget.resizing = false;
        widget.resize_handle = None;
        widget.resize_start = None;
    }
}

/// Tab strip entry under `point`, as `(leaf path, tab index, window)`.
fn tab_at(state: &UiDockState, point: UiPoint) -> Option<(Vec<usize>, usize, UiId)> {
    state.regions.leaves.iter().find_map(|leaf| {
        let has_strip = leaf.tabs.len() > 1 || leaf.is_viewport;
        if !has_strip {
            return None;
        }
        let strip = UiRect::new(leaf.rect.x, leaf.rect.y, leaf.rect.width, TAB_STRIP_HEIGHT);
        if !strip.contains(point) {
            return None;
        }
        let tab_width = strip.width / leaf.tabs.len() as f32;
        let index = ((point.x - strip.x) / tab_width).floor().max(0.0) as usize;
        let index = index.min(leaf.tabs.len().saturating_sub(1));
        Some((leaf.path.clone(), index, leaf.tabs[index].clone()))
    })
}

/// Closes a docked tab the same way a Ctrl-click does.
fn close_tab_hit(world: &mut World, path: &[usize], index: usize, window: &UiId) {
    let mut closed = false;
    if let Some(mut state) = world.get_resource_mut::<UiDockState>() {
        if is_viewport_window(window) {
            let placement = state.layout.viewport_placement(path);
            let removed = state.layout.close_tab(path, index).is_some()
                || state.layout.remove_viewport().is_some();
            if removed {
                state.saved_viewport = Some(placement);
            }
        } else {
            closed =
                state.layout.close_tab(path, index).is_some() || state.layout.remove_window(window);
        }
        state.layout_dirty = true;
    }
    if !closed {
        return;
    }
    // Detaching the tab would otherwise leave the window floating with its
    // old dock geometry, or keep an empty frame when its tab content stays
    // hidden. Close the window as well and let the owning application decide
    // when to open it again.
    if let Some(entity) = world
        .get_resource::<UiForest>()
        .and_then(|forest| forest.find(window))
    {
        set_floating_open(world, entity, false);
        set_window_visible(world, entity, false);
    }
    if let Some(mut state) = world.get_resource_mut::<UiDockState>() {
        state.closed.push(window.clone());
    }
}

/// Closes a floating window from its title-bar button.
fn close_floating_hit(world: &mut World, window: &UiId) {
    if window.as_str() == FLOATING_VIEWPORT_WINDOW {
        if let Some(mut state) = world.get_resource_mut::<UiDockState>() {
            state.close_viewport();
        }
        return;
    }
    if let Some(entity) = world
        .get_resource::<UiForest>()
        .and_then(|forest| forest.find(window))
    {
        set_floating_open(world, entity, false);
        set_window_visible(world, entity, false);
    }
    if let Some(mut state) = world.get_resource_mut::<UiDockState>() {
        state.closed.push(window.clone());
    }
}

/// Closes a standalone floating window from its title-bar button.
///
/// Docked windows are closed through their leaf or tab strip, and tabbed
/// floating windows use the tab strip's close button, so both are skipped here.
fn close_floating_at(world: &mut World, point: UiPoint) -> bool {
    let Some((window, rect)) = top_floating_at(world, point, None) else {
        return false;
    };
    if is_docked_window(world, &window) || is_tabbed_window(world, &window) {
        return false;
    }
    if !window_close_rect(rect).contains(point) {
        return false;
    }
    close_floating_hit(world, &window);
    true
}

fn start_interaction(world: &mut World, input: &UiInputState) {
    let point = input.pointer;
    let floating = top_floating_at(world, point, None);

    // A free-floating window owns every press inside its bounds. Dock chrome
    // painted underneath it (splitters, tab strips, hidden panels) must not
    // react, or dragging the window resizes a panel or drags the wrong tab.
    // The title-bar close button is handled by `close_floating_at` before this.
    if let Some((window, rect)) = &floating
        && !is_docked_window(world, window)
    {
        if dock_lock_visible(world, window) && dock_lock_rect(*rect).contains(point) {
            if let Some(mut state) = world.get_resource_mut::<UiDockState>() {
                state.toggle_dock_lock(window);
            }
            return;
        }
        if point.y <= rect.y + FLOATING_WINDOW_TITLE_HEIGHT
            && crate::widgets::window_resize_handle(world, window, *rect, point).is_none()
            && let Some(mut state) = world.get_resource_mut::<UiDockState>()
        {
            state.drag = Some(DockDrag::Window {
                window: window.clone(),
                start: point,
                origin: UiPoint::new(rect.x, rect.y),
                size: (rect.width, rect.height),
                current: point,
                moved: false,
            });
        }
        return;
    }

    let splitter = world.get_resource::<UiDockState>().and_then(|state| {
        state
            .regions
            .splitters
            .iter()
            .find(|splitter| splitter.rect.contains(point))
            .cloned()
    });
    if let Some(splitter) = splitter {
        let horizontal = splitter.axis.is_horizontal();
        let start = if horizontal { point.x } else { point.y };
        if let Some(mut state) = world.get_resource_mut::<UiDockState>() {
            state.drag = Some(DockDrag::Splitter {
                path: splitter.path,
                start,
                base_ratio: splitter.ratio,
                total: splitter.total.max(1.0),
                min_ratio: splitter.min_ratio,
                max_ratio: splitter.max_ratio,
                horizontal,
            });
        }
        return;
    }

    // The dock-lock toggle for a free-floating window is handled at the top of
    // this function, where the press is claimed before any dock chrome.

    // A single docked window keeps its close button in its own title bar.
    let title_close = world.get_resource::<UiDockState>().and_then(|state| {
        state.regions.leaves.iter().find_map(|leaf| {
            if leaf.tabs.len() != 1 || leaf.is_viewport {
                return None;
            }
            let window = leaf.tabs.first()?.clone();
            // Only close the window that is actually under the pointer, so an
            // overlapping floating window keeps its own clicks.
            if floating.as_ref().is_none_or(|(top, _)| top != &window) {
                return None;
            }
            window_close_rect(leaf.rect)
                .contains(point)
                .then(|| (leaf.path.clone(), window))
        })
    });
    if let Some((path, window)) = title_close {
        close_tab_hit(world, &path, 0, &window);
        return;
    }

    // Tab strip interactions: the close button removes a tab, middle-click or
    // ctrl-click closes it, and dragging reorders.
    let tab_hit = world
        .get_resource::<UiDockState>()
        .and_then(|state| tab_at(&state, point));
    if let Some((path, index, window)) = tab_hit {
        let on_close = world.get_resource::<UiDockState>().is_some_and(|state| {
            state.regions.leaves.iter().any(|leaf| {
                leaf.path == path
                    && tab_close_at(
                        UiRect::new(leaf.rect.x, leaf.rect.y, leaf.rect.width, TAB_STRIP_HEIGHT),
                        leaf.tabs.len(),
                        point,
                    ) == Some(index)
            })
        });
        if on_close || input.modifiers.ctrl {
            close_tab_hit(world, &path, index, &window);
            return;
        }
        if let Some(mut state) = world.get_resource_mut::<UiDockState>() {
            state.tab_drag = Some(TabDrag {
                path,
                from: index,
                window,
                start: point,
                current: point,
                moved: false,
            });
        }
        return;
    }

    if let Some((window, rect)) = floating
        && point.y <= rect.y + FLOATING_WINDOW_TITLE_HEIGHT
        && !is_tabbed_window(world, &window)
        && let Some(mut state) = world.get_resource_mut::<UiDockState>()
    {
        state.drag = Some(DockDrag::Window {
            window,
            start: point,
            origin: UiPoint::new(rect.x, rect.y),
            size: (rect.width, rect.height),
            current: point,
            moved: false,
        });
    }
}

pub(crate) fn is_docked_window(world: &World, id: &UiId) -> bool {
    world
        .get_resource::<UiForest>()
        .and_then(|forest| forest.find(id))
        .and_then(|entity| {
            world
                .get_component_store::<UiDocked>()
                .map(|store| store.get_component(entity.index).is_some())
        })
        .unwrap_or(false)
}

/// Whether `window` currently shows the title-bar dock-lock toggle.
///
/// Docked windows and the dock-owned floating viewport window do not; only
/// windows that can be dragged onto a dock target offer the toggle.
pub(crate) fn dock_lock_visible(world: &World, window: &UiId) -> bool {
    if window.as_str() == FLOATING_VIEWPORT_WINDOW {
        return false;
    }
    world.get_resource::<UiDockState>().is_some_and(|state| {
        state.enabled && !state.is_non_dockable(window) && !is_docked_window(world, window)
    })
}

fn is_tabbed_window(world: &World, id: &UiId) -> bool {
    world
        .get_resource::<UiForest>()
        .and_then(|forest| forest.find(id))
        .and_then(|entity| {
            world
                .get_component_store::<UiDockTabbed>()
                .map(|store| store.get_component(entity.index).is_some())
        })
        .unwrap_or(false)
}

fn update_interaction(world: &mut World, input: &UiInputState) {
    let drag = world
        .get_resource::<UiDockState>()
        .and_then(|state| state.drag.clone());
    match drag {
        Some(DockDrag::Splitter {
            path,
            start,
            base_ratio,
            total,
            min_ratio,
            max_ratio,
            horizontal,
        }) => {
            let current = if horizontal {
                input.pointer.x
            } else {
                input.pointer.y
            };
            let ratio = (base_ratio + (current - start) / total).clamp(min_ratio, max_ratio);
            if let Some(mut state) = world.get_resource_mut::<UiDockState>()
                && state.layout.set_ratio(&path, ratio)
            {
                state.layout_dirty = true;
            }
        }
        Some(DockDrag::Window { start, .. }) => {
            let moved = (input.pointer.x - start.x).abs() + (input.pointer.y - start.y).abs() > 4.0;
            if let Some(mut state) = world.get_resource_mut::<UiDockState>()
                && let Some(DockDrag::Window {
                    current,
                    moved: drag_moved,
                    ..
                }) = state.drag.as_mut()
            {
                *current = input.pointer;
                *drag_moved |= moved && input.primary_down;
            }
        }
        None => update_tab_drag(world, input),
    }
}

/// Tracks tab drags and promotes a tab dragged out of its strip to a window
/// drag, so it can be docked into another leaf or the viewport.
fn update_tab_drag(world: &mut World, input: &UiInputState) {
    let Some(mut state) = world.get_resource_mut::<UiDockState>() else {
        return;
    };
    let Some(mut tab) = state.tab_drag.clone() else {
        return;
    };
    if !input.primary_down {
        return;
    }
    let dx = input.pointer.x - tab.start.x;
    let dy = input.pointer.y - tab.start.y;
    if let Some(current) = state.tab_drag.as_mut() {
        current.current = input.pointer;
    }
    if dx.abs() + dy.abs() > 6.0 {
        tab.moved = true;
        if let Some(current) = state.tab_drag.as_mut() {
            current.moved = true;
        }
    }
    if !tab.moved {
        return;
    }
    let Some(leaf) = state
        .regions
        .leaves
        .iter()
        .find(|leaf| leaf.path == tab.path)
        .cloned()
    else {
        return;
    };
    let strip = UiRect::new(leaf.rect.x, leaf.rect.y, leaf.rect.width, TAB_STRIP_HEIGHT);
    if strip.contains(input.pointer) {
        return;
    }
    if is_viewport_window(&tab.window) {
        // Keep the viewport in the tree while dragging so drop target paths
        // stay valid; `apply_drop` removes it when the tab is released.
        return;
    }
    let removed = state.layout.close_tab(&tab.path, tab.from).is_some();
    if removed {
        state.layout_dirty = true;
        state.tab_drag = None;
        state.drag = Some(DockDrag::Window {
            window: tab.window,
            start: input.pointer,
            origin: input.pointer,
            size: (
                leaf.rect.width,
                (leaf.rect.height - TAB_STRIP_HEIGHT).max(40.0),
            ),
            current: input.pointer,
            moved: true,
        });
    }
}

fn finish_interaction(world: &mut World, input: &UiInputState) {
    let (drag, tab_drag) = {
        let Some(mut state) = world.get_resource_mut::<UiDockState>() else {
            return;
        };
        (state.drag.take(), state.tab_drag.take())
    };
    let (bounds, regions) = {
        let Some(state) = world.get_resource::<UiDockState>() else {
            return;
        };
        let bounds = dock_bounds(world, &state).unwrap_or_default();
        // Resolve against the current tree: a promoted tab changed the layout
        // since the last `apply`, so the stored regions may be stale.
        (bounds, state.layout.regions(bounds))
    };

    if let Some(tab_drag) = tab_drag
        && tab_drag.moved
    {
        let leaf = regions
            .leaves
            .iter()
            .find(|leaf| leaf.path == tab_drag.path)
            .cloned();
        let in_strip = leaf.as_ref().is_some_and(|leaf| {
            UiRect::new(leaf.rect.x, leaf.rect.y, leaf.rect.width, TAB_STRIP_HEIGHT)
                .contains(input.pointer)
        });
        if in_strip {
            if let Some(leaf) = leaf {
                let strip =
                    UiRect::new(leaf.rect.x, leaf.rect.y, leaf.rect.width, TAB_STRIP_HEIGHT);
                let tab_width = strip.width / leaf.tabs.len().max(1) as f32;
                let to = (((input.pointer.x - strip.x) / tab_width).floor().max(0.0) as usize)
                    .min(leaf.tabs.len().saturating_sub(1));
                if let Some(mut state) = world.get_resource_mut::<UiDockState>()
                    && state.layout.reorder_tab(&tab_drag.path, tab_drag.from, to)
                {
                    state.layout_dirty = true;
                }
            }
        } else {
            // Released outside the strip before the frame promoted the drag:
            // remove the tab and dock it at the release point. The viewport
            // stays in the tree until `apply_drop` docks or floats it, so the
            // target path is resolved against the current tree.
            let viewport = is_viewport_window(&tab_drag.window);
            let removed = if viewport {
                true
            } else if let Some(mut state) = world.get_resource_mut::<UiDockState>()
                && state
                    .layout
                    .close_tab(&tab_drag.path, tab_drag.from)
                    .is_some()
            {
                state.layout_dirty = true;
                true
            } else {
                false
            };
            if !removed {
                return;
            }
            let target = drop_target(world, &regions, bounds, input.pointer, &tab_drag.window);
            apply_drop(world, &tab_drag.window, target, bounds, input.pointer);
        }
    }

    let Some(drag) = drag else {
        return;
    };
    let DockDrag::Window { window, moved, .. } = drag else {
        return;
    };
    if !moved {
        return;
    }
    let target = drop_target(world, &regions, bounds, input.pointer, &window);
    apply_drop(world, &window, target, bounds, input.pointer);
}

fn floating_viewport_rect(bounds: UiRect, point: UiPoint) -> UiRect {
    let width = (bounds.width * 0.6)
        .clamp(320.0, 960.0)
        .min(bounds.width.max(1.0));
    let height = (bounds.height * 0.6)
        .clamp(240.0, 720.0)
        .min(bounds.height.max(1.0));
    let max_x = (bounds.x + bounds.width - width).max(bounds.x);
    let max_y = (bounds.y + bounds.height - FLOATING_WINDOW_TITLE_HEIGHT).max(bounds.y);
    UiRect::new(
        (point.x - width * 0.5).clamp(bounds.x, max_x),
        (point.y - FLOATING_WINDOW_TITLE_HEIGHT * 0.5).clamp(bounds.y, max_y),
        width,
        height,
    )
}

fn apply_drop(
    world: &mut World,
    window: &UiId,
    target: DropTarget,
    bounds: UiRect,
    point: UiPoint,
) {
    let suppressed = world
        .get_resource::<UiDockState>()
        .is_some_and(|state| state.suppress_dock || state.dock_locked(window));
    let target = if suppressed {
        DropTarget::Float
    } else {
        target
    };
    let floating_id: UiId = FLOATING_VIEWPORT_WINDOW.into();
    let viewport_drag = is_viewport_window(window) || *window == floating_id;
    if viewport_drag {
        let Some(mut state) = world.get_resource_mut::<UiDockState>() else {
            return;
        };
        match target {
            DropTarget::Float => {
                if state.floating_viewport {
                    state.float_viewport(floating_viewport_rect(bounds, point));
                } else {
                    state.open_viewport();
                }
            }
            DropTarget::Viewport(side) => {
                let window = viewport_id();
                let result = if state.layout.has_viewport() {
                    state.layout.dock_into_viewport(window, side)
                } else {
                    state.layout.dock_root(window, side)
                };
                if let Err(error) = result {
                    log::warn!("Docking the viewport failed: {error}");
                } else {
                    state.layout.viewport_mode = UiViewportMode::Docked;
                    state.layout_dirty = true;
                }
            }
            DropTarget::Root(side) => {
                let window = viewport_id();
                if let Err(error) = state.layout.dock_root(window, side) {
                    log::warn!("Docking the viewport failed: {error}");
                } else {
                    state.layout.viewport_mode = UiViewportMode::Docked;
                    state.layout_dirty = true;
                }
            }
            DropTarget::Leaf(path) => {
                if !state.dock_floating_viewport(&path, UiDockSide::Center) {
                    // The target path can be stale because removing the
                    // viewport collapses the tree. Keep the viewport usable
                    // instead of losing it.
                    if state.floating_viewport {
                        state.float_viewport(floating_viewport_rect(bounds, point));
                    } else {
                        state.open_viewport();
                    }
                }
            }
            DropTarget::Split(path, side) => {
                let window = viewport_id();
                if state.layout.dock_window(window, &path, side).is_err() {
                    if state.floating_viewport {
                        state.float_viewport(floating_viewport_rect(bounds, point));
                    } else {
                        state.open_viewport();
                    }
                } else {
                    state.layout.viewport_mode = UiViewportMode::Docked;
                    state.layout_dirty = true;
                }
            }
        }
        return;
    }
    match target {
        DropTarget::Viewport(side) => {
            if let Some(mut state) = world.get_resource_mut::<UiDockState>() {
                let result = if state.layout.has_viewport() {
                    state.layout.dock_into_viewport(window.clone(), side)
                } else {
                    // Nothing is docked to split; the game-window edge is the
                    // closest visible target for the same side.
                    state.layout.dock_root(window.clone(), side)
                };
                match result {
                    Ok(()) => state.layout_dirty = true,
                    Err(error) => log::warn!("Docking '{window}' failed: {error}"),
                }
            }
        }
        DropTarget::Root(side) => {
            if let Some(mut state) = world.get_resource_mut::<UiDockState>() {
                if let Err(error) = state.layout.dock_root(window.clone(), side) {
                    log::warn!("Docking '{window}' failed: {error}");
                } else {
                    state.layout_dirty = true;
                }
            }
        }
        DropTarget::Split(path, side) => {
            let mut split = false;
            if let Some(mut state) = world.get_resource_mut::<UiDockState>() {
                match state.layout.dock_window(window.clone(), &path, side) {
                    Ok(()) => {
                        state.layout_dirty = true;
                        split = true;
                    }
                    Err(error) => log::warn!("Splitting with '{window}' failed: {error}"),
                }
            }
            if !split {
                clamp_floating_window(world, window, bounds);
            }
        }
        DropTarget::Leaf(path) => {
            let mut docked = false;
            if let Some(mut state) = world.get_resource_mut::<UiDockState>() {
                match state.layout.add_tab(&path, window.clone()) {
                    Ok(()) => {
                        state.layout_dirty = true;
                        docked = true;
                    }
                    Err(error) => log::warn!("Docking '{window}' failed: {error}"),
                }
            }
            if !docked {
                // A stale target keeps the window floating where the drag left
                // it instead of dropping it.
                clamp_floating_window(world, window, bounds);
            }
        }
        DropTarget::Float => {
            if let Some(mut state) = world.get_resource_mut::<UiDockState>() {
                state.undock(window);
            }
            clamp_floating_window(world, window, bounds);
        }
    }
}

/// Where a released window should go.
#[derive(Clone, Debug, PartialEq, Eq)]
enum DropTarget {
    /// Leave the window floating.
    Float,
    /// Split the viewport on this side.
    Viewport(UiDockSide),
    /// Split the whole dock tree on this side.
    Root(UiDockSide),
    /// Add the window as a tab in this leaf.
    Leaf(Vec<usize>),
    /// Split this leaf on the given side.
    Split(Vec<usize>, UiDockSide),
}

/// Painted rectangle for the active drag.
struct DropHint {
    rect: UiRect,
    /// No dock target: outline the window instead of filling a dock region.
    floating: bool,
}

/// Paint order of the drop hint.
///
/// Above every floating window and below menus and modals.
const DROP_OVERLAY_Z: i32 = 900_000_000;

fn drop_target(
    world: &World,
    regions: &UiDockRegions,
    bounds: UiRect,
    point: UiPoint,
    dragging: &UiId,
) -> DropTarget {
    if !bounds.contains(point) {
        return DropTarget::Float;
    }
    // A window is opaque: never resolve a leaf the user cannot see below one.
    // Only the game-window edge stays reachable, so a drop through a floating
    // window docks against the window or leaves the window floating.
    if let Some((window, _)) = top_floating_at(world, point, Some(dragging))
        && !is_docked_window(world, &window)
    {
        return window_edge_target(bounds, point);
    }
    // Dropping on an existing panel tabs into it, even near the outer edge.
    if let Some(leaf) = regions
        .leaves
        .iter()
        .find(|leaf| !leaf.viewport_active && leaf.rect.contains(point))
    {
        let band = (leaf.rect.width.min(leaf.rect.height) * 0.2).clamp(16.0, 48.0);
        let side = if point.x <= leaf.rect.x + band {
            Some(UiDockSide::Left)
        } else if point.x >= leaf.rect.x + leaf.rect.width - band {
            Some(UiDockSide::Right)
        } else if point.y <= leaf.rect.y + band {
            Some(UiDockSide::Top)
        } else if point.y >= leaf.rect.y + leaf.rect.height - band {
            Some(UiDockSide::Bottom)
        } else {
            None
        };
        return match side {
            Some(side) => DropTarget::Split(leaf.path.clone(), side),
            None => DropTarget::Leaf(leaf.path.clone()),
        };
    }
    if let Some(viewport) = regions.viewport
        && viewport.contains(point)
    {
        // A thin band at the host edge expands to the full height/width;
        // further in splits only the viewport.
        if let Some(side) = host_edge(bounds, point, 24.0) {
            return DropTarget::Root(side);
        }
        let edge_x = (viewport.width * 0.15).max(24.0);
        let edge_y = (viewport.height * 0.15).max(24.0);
        let side = if point.x < viewport.x + edge_x {
            Some(UiDockSide::Left)
        } else if point.x > viewport.x + viewport.width - edge_x {
            Some(UiDockSide::Right)
        } else if point.y < viewport.y + edge_y {
            Some(UiDockSide::Top)
        } else if point.y > viewport.y + viewport.height - edge_y {
            Some(UiDockSide::Bottom)
        } else {
            None
        };
        if let Some(side) = side {
            return DropTarget::Viewport(side);
        }
        // The viewport centre is the detach/drop-out zone; dropping a window
        // here leaves it floating. Tabbing into the viewport group targets the
        // strip below.
        return DropTarget::Float;
    }
    if let Some(leaf) = regions
        .leaves
        .iter()
        .find(|leaf| leaf.viewport_active && leaf.rect.contains(point))
    {
        // Dropping on the viewport tab strip rejoins its tab group.
        return DropTarget::Leaf(leaf.path.clone());
    }
    DropTarget::Float
}

/// Side of the host rectangle inside `band` of its edge, checking x first.
fn host_edge(bounds: UiRect, point: UiPoint, band: f32) -> Option<UiDockSide> {
    if point.x <= bounds.x + band {
        Some(UiDockSide::Left)
    } else if point.x >= bounds.x + bounds.width - band {
        Some(UiDockSide::Right)
    } else if point.y <= bounds.y + band {
        Some(UiDockSide::Top)
    } else if point.y >= bounds.y + bounds.height - band {
        Some(UiDockSide::Bottom)
    } else {
        None
    }
}

/// Drop target for a point over a window the dock cannot see through.
fn window_edge_target(bounds: UiRect, point: UiPoint) -> DropTarget {
    host_edge(bounds, point, 24.0)
        .map(DropTarget::Root)
        .unwrap_or(DropTarget::Float)
}

fn drop_rect(target: &DropTarget, regions: &UiDockRegions, bounds: UiRect) -> Option<UiRect> {
    match target {
        DropTarget::Float => None,
        DropTarget::Leaf(path) => regions
            .leaves
            .iter()
            .find(|leaf| &leaf.path == path)
            .map(|leaf| leaf.rect),
        DropTarget::Split(path, side) => regions
            .leaves
            .iter()
            .find(|leaf| &leaf.path == path)
            .map(|leaf| half_rect(leaf.rect, *side)),
        DropTarget::Root(side) => Some(half_rect(bounds, *side)),
        DropTarget::Viewport(side) => regions.viewport.map(|viewport| half_rect(viewport, *side)),
    }
}

fn half_rect(rect: UiRect, side: UiDockSide) -> UiRect {
    let half_width = rect.width * 0.5;
    let half_height = rect.height * 0.5;
    match side {
        UiDockSide::Left => UiRect::new(rect.x, rect.y, half_width, rect.height),
        UiDockSide::Right => UiRect::new(rect.x + half_width, rect.y, half_width, rect.height),
        UiDockSide::Top => UiRect::new(rect.x, rect.y, rect.width, half_height),
        UiDockSide::Bottom => UiRect::new(rect.x, rect.y + half_height, rect.width, half_height),
        UiDockSide::Center => rect,
    }
}

fn update_drop_overlay(world: &mut World, host: Entity, hint: Option<DropHint>) {
    let id: UiId = "__dock_drop_overlay".into();
    let existing = world
        .get_resource::<UiForest>()
        .and_then(|forest| forest.find(&id));
    if existing.is_none() && hint.is_none() {
        return;
    }
    let entity = existing.unwrap_or_else(|| {
        let entity = world.spawn_entity();
        let mut node = UiNode::new(id.clone());
        node.parent = Some(host);
        world
            .attach_component(&entity, node)
            .expect("dock overlay entity");
        world
            .attach_component(&entity, UiLayout::default().absolute())
            .expect("dock overlay entity");
        world
            .attach_component(&entity, UiStyle::default().visible(false))
            .expect("dock overlay entity");
        world
            .attach_component(&entity, UiDirty::ALL)
            .expect("dock overlay entity");
        // The hint paints above floating windows but must never take input.
        world
            .attach_component(
                &entity,
                UiInteraction {
                    disabled: true,
                    ..Default::default()
                },
            )
            .expect("dock overlay entity");
        world
            .attach_component(&entity, crate::node::UiPaintOrder(DROP_OVERLAY_Z))
            .expect("dock overlay entity");
        if let Some(mut forest) = world.get_resource_mut::<UiForest>() {
            forest.insert(id, entity);
        }
        if let Some(store) = world.get_component_store_mut::<UiNode>()
            && let Some(parent) = store.get_mut_store().get_component_mut(host.index)
            && !parent.children.contains(&entity)
        {
            parent.children.push(entity);
        }
        entity
    });

    let Some(hint) = hint else {
        if let Some(mut style) = world
            .get_component_store::<UiStyle>()
            .and_then(|store| store.get_component(entity.index).cloned())
            && style.visible != Some(false)
        {
            style.visible = Some(false);
            let _ = world.attach_component(&entity, style);
            mark_dirty(world, entity, UiDirty::PAINT);
        }
        return;
    };

    let layout = UiLayout::default()
        .absolute()
        .inset(UiEdges {
            left: UiDimension::Length(hint.rect.x),
            right: UiDimension::Auto,
            top: UiDimension::Length(hint.rect.y),
            bottom: UiDimension::Auto,
        })
        .size(hint.rect.width, hint.rect.height);
    let mut style = UiStyle::default().radius(4.0).visible(true);
    if !hint.floating {
        style = style.background(UiColor::rgba([0.25, 0.5, 0.9, 0.16]));
    }
    style.border = Some(crate::style::UiBorder {
        width: if hint.floating { 1.0 } else { 2.0 },
        color: UiColor::token("accent"),
    });
    let _ = world.attach_component(&entity, layout);
    let _ = world.attach_component(&entity, style);
    mark_dirty(world, entity, UiDirty::LAYOUT | UiDirty::PAINT);
}

/// Painted rectangle of a window, when it has been laid out.
fn window_paint_rect(world: &World, window: &UiId) -> Option<UiRect> {
    let entity = world.get_resource::<UiForest>()?.find(window)?;
    world
        .get_component_store::<crate::node::UiComputed>()?
        .get_component(entity.index)
        .map(|computed| computed.rect)
}

/// Keeps a detached window inside the dock bounds after a drop.
fn clamp_floating_window(world: &mut World, window: &UiId, bounds: UiRect) {
    let Some(entity) = world
        .get_resource::<UiForest>()
        .and_then(|forest| forest.find(window))
    else {
        return;
    };
    set_window_visible(world, entity, true);
    let Some(rect) = world
        .get_component_store::<crate::node::UiComputed>()
        .and_then(|store| {
            store
                .get_component(entity.index)
                .map(|computed| computed.rect)
        })
    else {
        return;
    };
    let max_x = (bounds.x + bounds.width - rect.width.min(bounds.width)).max(bounds.x);
    let max_y = (bounds.y + bounds.height - FLOATING_WINDOW_TITLE_HEIGHT).max(bounds.y);
    let x = rect.x.clamp(bounds.x, max_x);
    let y = rect.y.clamp(bounds.y, max_y);
    if (x - rect.x).abs() > 0.01 || (y - rect.y).abs() > 0.01 {
        apply_window_layout(
            world,
            window,
            UiRect::new(x, y, rect.width, rect.height),
            None,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bounds() -> UiRect {
        UiRect::new(0.0, 0.0, 1280.0, 720.0)
    }

    fn floating_window(id: &str, title: &str) -> crate::UiDocumentNode {
        crate::UiDocumentNode::new(id)
            .layout(crate::UiLayout::default().absolute().size(200.0, 150.0))
            .widget(UiWidgetSpec::FloatingWindow {
                title: title.to_string(),
                open: true,
            })
    }

    fn dock_host(world: &mut World, children: impl IntoIterator<Item = crate::UiDocumentNode>) {
        let mut root = crate::UiDocumentNode::new("dock_host")
            .layout(crate::UiLayout::column().size(400.0, 300.0));
        root.children.extend(children);
        root.view = Some(crate::UiView::new(400.0, 300.0));
        crate::UiBuilder::new().root(root).build(world).unwrap();
    }

    fn window_entity(world: &World, id: &str) -> Entity {
        world
            .get_resource::<UiForest>()
            .unwrap()
            .find(&UiId::from(id))
            .expect("window")
    }

    fn window_rect(world: &World, id: &str) -> UiRect {
        let entity = window_entity(world, id);
        let computed = world
            .get_component_store::<crate::node::UiComputed>()
            .expect("computed store");
        computed
            .get_component(entity.index)
            .expect("window layout")
            .rect
    }

    fn window_open(world: &World, entity: Entity) -> bool {
        let widgets = world.get_component_store::<UiWidget>().unwrap();
        match &widgets
            .get_component(entity.index)
            .expect("window widget")
            .spec
        {
            UiWidgetSpec::FloatingWindow { open, .. } => *open,
            _ => panic!("window is not a floating window"),
        }
    }

    /// Drop target over a bare dock tree with no floating windows in front.
    fn tree_target(regions: &UiDockRegions, point: UiPoint) -> DropTarget {
        drop_target(
            &World::new(),
            regions,
            bounds(),
            point,
            &UiId::from("__none"),
        )
    }

    #[test]
    fn root_edge_expands_while_viewport_edge_sandwiches() {
        let layout = UiDockLayout::default();
        let regions = layout.regions(bounds());
        let viewport = regions.viewport.unwrap();
        let y = viewport.y + viewport.height * 0.5;
        assert_eq!(
            tree_target(&regions, UiPoint::new(bounds().x + bounds().width - 4.0, y)),
            DropTarget::Root(UiDockSide::Right)
        );
        assert_eq!(
            tree_target(
                &regions,
                UiPoint::new(bounds().x + bounds().width - 40.0, y)
            ),
            DropTarget::Viewport(UiDockSide::Right)
        );
    }

    #[test]
    fn panel_edges_split_a_leaf_into_another_column() {
        let mut layout = UiDockLayout::new(UiDockNode::split_with(
            UiDockAxis::Horizontal,
            0.3,
            UiDockNode::leaf("scene"),
            UiDockNode::viewport(),
        ));
        let regions = layout.regions(bounds());
        let scene = regions
            .leaves
            .iter()
            .find(|leaf| leaf.tabs.first().is_some_and(|id| id.as_str() == "scene"))
            .expect("scene leaf");
        assert_eq!(
            tree_target(
                &regions,
                UiPoint::new(scene.rect.x + scene.rect.width - 4.0, scene.rect.y + 80.0)
            ),
            DropTarget::Split(scene.path.clone(), UiDockSide::Right)
        );
        assert_eq!(
            tree_target(
                &regions,
                UiPoint::new(
                    scene.rect.x + scene.rect.width * 0.5,
                    scene.rect.y + scene.rect.height * 0.5
                )
            ),
            DropTarget::Leaf(scene.path.clone())
        );
        layout
            .dock_window("inspector".into(), &scene.path, UiDockSide::Right)
            .unwrap();
        let regions = layout.regions(bounds());
        assert_eq!(
            regions
                .leaves
                .iter()
                .filter(|leaf| !leaf.is_viewport)
                .count(),
            2
        );
    }

    #[test]
    fn root_docking_spans_the_full_height() {
        let mut layout = UiDockLayout::default();
        layout
            .dock_root("inspector".into(), UiDockSide::Right)
            .unwrap();
        let regions = layout.regions(bounds());
        let inspector = regions
            .leaves
            .iter()
            .find(|leaf| {
                leaf.tabs
                    .first()
                    .is_some_and(|id| id.as_str() == "inspector")
            })
            .unwrap();
        assert_eq!(inspector.rect.height, bounds().height);
        assert!(inspector.rect.x > bounds().x + bounds().width * 0.5);
        assert!(regions.viewport.is_some());
    }

    #[test]
    fn drop_targets_reach_every_dock_region() {
        let layout = UiDockLayout::new(UiDockNode::split_with(
            UiDockAxis::Horizontal,
            0.2,
            UiDockNode::leaf("left"),
            UiDockNode::split_with(
                UiDockAxis::Horizontal,
                0.78,
                UiDockNode::split_with(
                    UiDockAxis::Vertical,
                    0.75,
                    UiDockNode::viewport(),
                    UiDockNode::leaf("bottom"),
                ),
                UiDockNode::leaf("right"),
            ),
        ));
        let regions = layout.regions(bounds());
        let leaf = |name: &str| {
            regions
                .leaves
                .iter()
                .find(|leaf| leaf.tabs.first().is_some_and(|id| id.as_str() == name))
                .cloned()
                .unwrap_or_else(|| panic!("missing leaf {name}"))
        };
        let centre =
            |rect: UiRect| UiPoint::new(rect.x + rect.width * 0.5, rect.y + rect.height * 0.5);

        let left = leaf("left");
        let right = leaf("right");
        let bottom = leaf("bottom");
        assert_eq!(
            tree_target(&regions, centre(left.rect)),
            DropTarget::Leaf(left.path.clone())
        );
        assert_eq!(
            tree_target(&regions, centre(right.rect)),
            DropTarget::Leaf(right.path.clone())
        );
        assert_eq!(
            tree_target(&regions, centre(bottom.rect)),
            DropTarget::Leaf(bottom.path.clone())
        );

        let viewport = regions.viewport.unwrap();
        assert_eq!(
            tree_target(
                &regions,
                UiPoint::new(
                    viewport.x + viewport.width * 0.5,
                    viewport.y + viewport.height - 4.0
                )
            ),
            DropTarget::Viewport(UiDockSide::Bottom)
        );
        assert_eq!(
            tree_target(
                &regions,
                UiPoint::new(
                    viewport.x + viewport.width - 4.0,
                    viewport.y + viewport.height * 0.5
                )
            ),
            DropTarget::Viewport(UiDockSide::Right)
        );
        assert_eq!(
            tree_target(&regions, UiPoint::new(5000.0, 5000.0)),
            DropTarget::Float
        );
    }

    #[test]
    fn strips_follow_tab_group_changes() {
        let mut world = World::new();
        crate::init(&mut world);
        let root = crate::UiDocumentNode::new("dock_host")
            .layout(crate::UiLayout::column().size(1200.0, 800.0))
            .style(crate::UiStyle::default());
        let mut root = root;
        root.view = Some(crate::UiView::new(1200.0, 800.0));
        crate::UiBuilder::new()
            .root(root)
            .build(&mut world)
            .unwrap();

        let state = UiDockState {
            enabled: true,
            host: Some("dock_host".into()),
            layout: UiDockLayout::new(UiDockNode::split_with(
                UiDockAxis::Horizontal,
                0.25,
                UiDockNode::tabs(["outliner", "themes"]),
                UiDockNode::viewport(),
            )),
            ..Default::default()
        };
        world.insert_resource(state);
        apply(&mut world);
        assert_eq!(
            strip_tabs(&world),
            vec![vec!["outliner".to_string(), "themes".to_string()]]
        );
        assert!(
            world
                .get_resource::<UiForest>()
                .unwrap()
                .find(&"__dock_tabs:1".into())
                .is_some(),
            "the lone viewport should have a draggable tab strip"
        );

        let mut state = world.get_resource_mut::<UiDockState>().unwrap();
        state.layout.add_tab(&[0], "diagnostics".into()).unwrap();
        drop(state);
        apply(&mut world);
        assert_eq!(
            strip_tabs(&world),
            vec![vec![
                "outliner".to_string(),
                "themes".to_string(),
                "diagnostics".to_string()
            ]]
        );

        let mut state = world.get_resource_mut::<UiDockState>().unwrap();
        state.layout.close_tab(&[0], 0);
        drop(state);
        apply(&mut world);
        assert_eq!(
            strip_tabs(&world),
            vec![vec!["themes".to_string(), "diagnostics".to_string()]]
        );

        let mut state = world.get_resource_mut::<UiDockState>().unwrap();
        state.layout.close_tab(&[0], 0);
        drop(state);
        apply(&mut world);
        assert!(strip_tabs(&world).is_empty());
        assert!(
            world
                .get_resource::<UiForest>()
                .unwrap()
                .find(&"__dock_tabs:0".into())
                .is_none()
        );
    }

    fn strip_tabs(world: &World) -> Vec<Vec<String>> {
        let widgets = world.get_component_store::<UiWidget>().unwrap();
        let mut strips: Vec<Vec<String>> = world
            .get_resource::<UiDockState>()
            .unwrap()
            .strips
            .values()
            .filter_map(|entity| {
                widgets
                    .get_component(entity.index)
                    .and_then(|widget| match &widget.spec {
                        UiWidgetSpec::Tabs { contents, .. } => {
                            Some(contents.iter().map(|id| id.as_str().to_string()).collect())
                        }
                        _ => None,
                    })
            })
            .filter(|tabs: &Vec<String>| !(tabs.len() == 1 && tabs[0] == VIEWPORT_WINDOW))
            .collect();
        strips.sort();
        strips
    }

    #[test]
    fn pruning_unknown_windows_collapses_tabs_and_keeps_viewport() {
        let mut layout = UiDockLayout::new(UiDockNode::split_with(
            UiDockAxis::Horizontal,
            0.2,
            UiDockNode::tabs(["outliner", "themes"]),
            UiDockNode::split_with(
                UiDockAxis::Vertical,
                0.75,
                UiDockNode::viewport(),
                UiDockNode::tabs(["diagnostics", "performance", "console"]),
            ),
        ));
        let keep: HashSet<UiId> = ["outliner", "diagnostics"]
            .into_iter()
            .map(UiId::from)
            .collect();
        assert!(layout.prune_windows(&keep));
        assert_eq!(
            layout.windows(),
            vec![UiId::from("outliner"), UiId::from("diagnostics")]
        );
        assert!(layout.has_viewport());
        let regions = layout.regions(bounds());
        assert!(regions.viewport.is_some());
        assert!(regions.leaves.iter().all(|leaf| leaf.tabs.len() <= 1));
    }

    #[test]
    fn pruning_every_window_leaves_an_empty_layout() {
        let mut layout = UiDockLayout::new(UiDockNode::tabs(["a", "b"]));
        assert!(layout.prune_windows(&HashSet::new()));
        assert!(!layout.is_default_viewport());
        assert!(!layout.has_viewport());
        assert_eq!(layout.viewport_mode, UiViewportMode::Closed);
    }

    #[test]
    fn viewport_shares_a_tab_group_with_panels() {
        let mut layout = UiDockLayout::new(UiDockNode::tabs([
            UiId::from(VIEWPORT_WINDOW),
            "outliner".into(),
        ]));
        let regions = layout.regions(bounds());
        assert!(regions.viewport.is_some());
        assert_eq!(regions.viewport_path, Some(Vec::new()));
        assert!(regions.leaves[0].viewport_active);
        assert!(!regions.leaves[0].is_viewport);

        assert!(layout.set_active(&[], 1));
        let regions = layout.regions(bounds());
        assert!(regions.viewport.is_none());
        assert!(!regions.leaves[0].viewport_active);
        assert_eq!(regions.viewport_path, Some(Vec::new()));
    }

    #[test]
    fn legacy_none_leaf_migrates_to_the_viewport_id() {
        let legacy = UiDockLayout::new(UiDockNode::split_with(
            UiDockAxis::Horizontal,
            0.2,
            UiDockNode::Leaf { window: None },
            UiDockNode::leaf("outliner"),
        ));
        let source = legacy.to_ron().unwrap();
        let layout = UiDockLayout::from_ron(&source).unwrap();
        assert!(layout.has_viewport());
        assert!(layout.contains(&UiId::from(VIEWPORT_WINDOW)));
        assert_eq!(layout.viewport_mode, UiViewportMode::Docked);
    }

    #[test]
    fn closing_and_reopening_the_viewport_restores_its_leaf() {
        let mut layout = UiDockLayout::new(UiDockNode::split_with(
            UiDockAxis::Horizontal,
            0.25,
            UiDockNode::viewport(),
            UiDockNode::leaf("outliner"),
        ));
        let placement = layout.close_viewport().expect("placement");
        assert!(!layout.has_viewport());
        assert_eq!(layout.viewport_mode, UiViewportMode::Closed);
        assert_eq!(placement.side, UiDockSide::Left);
        assert_eq!(placement.anchor, Some(UiId::from("outliner")));

        layout.restore_viewport(&placement).unwrap();
        assert!(layout.has_viewport());
        assert_eq!(layout.viewport_mode, UiViewportMode::Docked);
        assert!(layout.regions(bounds()).viewport.is_some());
    }

    /// A viewport tab that shares its group must leave the group when it floats
    /// or closes; the panel stays behind.
    fn tabbed_viewport() -> UiDockLayout {
        UiDockLayout::new(UiDockNode::tabs(["outliner", VIEWPORT_WINDOW]))
    }

    #[test]
    fn floating_a_tabbed_viewport_leaves_the_panel_behind() {
        let mut layout = tabbed_viewport();
        assert!(layout.has_viewport());
        let placement = layout
            .float_viewport(UiRect::new(100.0, 80.0, 640.0, 480.0))
            .expect("placement");
        assert!(!layout.has_viewport());
        assert_eq!(
            layout.viewport_mode,
            UiViewportMode::Floating {
                rect: UiRect::new(100.0, 80.0, 640.0, 480.0)
            }
        );
        assert_eq!(layout.windows(), vec![UiId::from("outliner")]);
        assert_eq!(placement.anchor, Some(UiId::from("outliner")));
        assert_eq!(placement.side, UiDockSide::Center);
        assert_eq!(layout.regions(bounds()).leaves.len(), 1);
        assert!(layout.regions(bounds()).viewport.is_none());
    }

    #[test]
    fn closing_a_tabbed_viewport_removes_the_tab() {
        let mut layout = tabbed_viewport();
        let placement = layout.close_viewport().expect("placement");
        assert!(!layout.has_viewport());
        assert_eq!(layout.viewport_mode, UiViewportMode::Closed);
        assert_eq!(layout.windows(), vec![UiId::from("outliner")]);

        layout.restore_viewport(&placement).unwrap();
        assert_eq!(layout.viewport_mode, UiViewportMode::Docked);
        let regions = layout.regions(bounds());
        assert!(regions.leaves[0].viewport_active);
        assert!(regions.viewport.is_some());
    }

    #[test]
    fn docking_beside_a_tabbed_viewport_splits_the_group() {
        let mut layout = tabbed_viewport();
        layout
            .dock_into_viewport("inspector".into(), UiDockSide::Right)
            .unwrap();
        assert!(layout.has_viewport());
        assert!(layout.contains(&UiId::from("inspector")));
        // The viewport group keeps its panel; the new window splits beside it.
        assert!(layout.contains(&UiId::from("outliner")));
        assert!(layout.focus_window(&UiId::from(VIEWPORT_WINDOW)));
        assert!(layout.regions(bounds()).viewport.is_some());
        assert!(
            layout
                .regions(bounds())
                .leaves
                .iter()
                .any(|leaf| leaf.tabs.contains(&UiId::from("inspector")))
        );
    }

    #[test]
    fn docking_a_panel_after_the_viewport_floats_keeps_both_recoverable() {
        let mut state = UiDockState::new(UiDockLayout::viewport());
        state.floating_viewport = true;
        state.float_viewport(UiRect::new(100.0, 80.0, 640.0, 480.0));
        assert!(!state.layout.has_viewport());
        assert!(state.layout.root == UiDockNode::Empty);

        state
            .layout
            .dock_root("outliner".into(), UiDockSide::Left)
            .unwrap();
        assert!(state.layout.contains(&"outliner".into()));

        state.dock_viewport();
        assert!(state.layout.has_viewport());
        assert!(state.layout.contains(&"outliner".into()));
    }

    #[test]
    fn dropping_into_the_root_works_after_the_viewport_floats() {
        let mut world = World::new();
        crate::init(&mut world);
        let mut state = UiDockState::new(UiDockLayout::viewport());
        state.floating_viewport = true;
        state.float_viewport(UiRect::new(100.0, 80.0, 640.0, 480.0));
        world.insert_resource(state);

        apply_drop(
            &mut world,
            &"inspector".into(),
            DropTarget::Root(UiDockSide::Right),
            bounds(),
            UiPoint::new(1270.0, 300.0),
        );

        let state = world.get_resource::<UiDockState>().unwrap();
        assert!(state.layout.contains(&"inspector".into()));
        assert!(state.viewport_floating());
        assert!(!state.layout.has_viewport());
    }

    #[test]
    fn floating_viewport_mode_round_trips_through_ron() {
        let mut layout = UiDockLayout::default();
        let rect = UiRect::new(80.0, 60.0, 640.0, 480.0);
        layout.float_viewport(rect);
        assert!(!layout.has_viewport());
        assert_eq!(layout.viewport_mode, UiViewportMode::Floating { rect });
        let source = layout.to_ron().unwrap();
        let restored = UiDockLayout::from_ron(&source).unwrap();
        assert_eq!(restored.viewport_mode, UiViewportMode::Floating { rect });
        assert!(!restored.has_viewport());
    }

    #[test]
    fn loading_a_layout_that_still_holds_the_viewport_docks_it() {
        // Layouts persisted before the viewport was removed on detach keep the
        // viewport in the tree while claiming it is floating; normalize repairs
        // that instead of restoring an empty tab next to a floating window.
        let mut layout = tabbed_viewport();
        layout.viewport_mode = UiViewportMode::Floating {
            rect: UiRect::new(10.0, 20.0, 640.0, 480.0),
        };
        let restored = UiDockLayout::from_ron(&layout.to_ron().unwrap()).unwrap();
        assert_eq!(restored.viewport_mode, UiViewportMode::Docked);
        assert!(restored.has_viewport());
    }

    #[test]
    fn default_layout_is_a_full_viewport() {
        let layout = UiDockLayout::default();
        let regions = layout.regions(bounds());
        assert_eq!(
            regions.viewport,
            Some(UiRect::new(
                0.0,
                TAB_STRIP_HEIGHT,
                bounds().width,
                bounds().height - TAB_STRIP_HEIGHT
            ))
        );
        assert_eq!(regions.leaves.len(), 1);
        assert!(regions.splitters.is_empty());
    }

    #[test]
    fn a_horizontal_split_reserves_the_viewport_and_a_splitter() {
        let layout = UiDockLayout::new(UiDockNode::split_with(
            UiDockAxis::Horizontal,
            0.25,
            UiDockNode::leaf("outliner"),
            UiDockNode::viewport(),
        ));
        let regions = layout.regions(bounds());
        assert_eq!(regions.leaves.len(), 2);
        assert_eq!(regions.splitters.len(), 1);
        let viewport = regions.viewport.unwrap();
        assert_eq!(viewport.x, 320.0);
        assert_eq!(viewport.width, 960.0);
        assert_eq!(regions.splitters[0].rect.x, 317.0);
    }

    #[test]
    fn ratios_clamp_to_the_minimum_child_size() {
        let mut layout = UiDockLayout::new(UiDockNode::split_with(
            UiDockAxis::Horizontal,
            0.01,
            UiDockNode::leaf("a"),
            UiDockNode::leaf("b"),
        ));
        layout.minimum = 140.0;
        let regions = layout.regions(bounds());
        let first = &regions.leaves[0].rect;
        assert!(first.width >= 140.0);
        assert!(layout.set_ratio(&[], 0.01));
        let regions = layout.regions(bounds());
        assert!(regions.leaves[0].rect.width >= 140.0);
    }

    #[test]
    fn docking_into_the_viewport_shrinks_it() {
        let mut layout = UiDockLayout::default();
        layout
            .dock_into_viewport("inspector".into(), UiDockSide::Right)
            .unwrap();
        let regions = layout.regions(bounds());
        let viewport = regions.viewport.unwrap();
        assert!(viewport.width < 1280.0);
        assert_eq!(viewport.x, 0.0);
        assert!(layout.contains(&"inspector".into()));
    }

    #[test]
    fn docking_twice_creates_tabs() {
        let mut layout = UiDockLayout::new(UiDockNode::leaf("outliner"));
        layout
            .dock_window("themes".into(), &[], UiDockSide::Center)
            .unwrap();
        let regions = layout.regions(bounds());
        assert_eq!(regions.leaves[0].tabs.len(), 2);
        assert_eq!(regions.leaves[0].active, 1);
    }

    #[test]
    fn docking_onto_a_sibling_survives_tree_collapse() {
        let mut layout = UiDockLayout::new(UiDockNode::split_with(
            UiDockAxis::Horizontal,
            0.5,
            UiDockNode::leaf("left"),
            UiDockNode::leaf("right"),
        ));
        // `right` is at path [1]. Removing `left` collapses the split, so the
        // old path would no longer point at a leaf.
        layout
            .dock_window("left".into(), &[1], UiDockSide::Center)
            .unwrap();
        assert_eq!(layout.windows(), vec!["right".into(), "left".into()]);
        let regions = layout.regions(bounds());
        assert_eq!(regions.leaves.len(), 1);
        assert_eq!(regions.leaves[0].tabs.len(), 2);
    }

    #[test]
    fn undocking_collapses_empty_split_sides() {
        let mut layout = UiDockLayout::new(UiDockNode::split_with(
            UiDockAxis::Vertical,
            0.7,
            UiDockNode::viewport(),
            UiDockNode::leaf("console"),
        ));
        layout.remove_window(&"console".into());
        assert!(layout.is_default_viewport());
    }

    #[test]
    fn tab_reorder_and_close_work() {
        let mut layout = UiDockLayout::new(UiDockNode::tabs(["a", "b", "c"]));
        assert!(layout.reorder_tab(&[], 0, 2));
        assert_eq!(layout.windows(), vec!["b".into(), "c".into(), "a".into()]);
        assert_eq!(layout.close_tab(&[], 1), Some("c".into()));
        assert_eq!(layout.windows(), vec!["b".into(), "a".into()]);
    }

    #[test]
    fn layout_round_trips_through_ron() {
        let layout = UiDockLayout::new(UiDockNode::split_with(
            UiDockAxis::Horizontal,
            0.22,
            UiDockNode::tabs(["outliner", "themes"]),
            UiDockNode::viewport(),
        ));
        let source = layout.to_ron().unwrap();
        assert_eq!(UiDockLayout::from_ron(&source).unwrap(), layout);
    }

    #[test]
    fn duplicate_windows_are_rejected() {
        let layout = UiDockLayout::new(UiDockNode::split_with(
            UiDockAxis::Horizontal,
            0.5,
            UiDockNode::leaf("outliner"),
            UiDockNode::leaf("outliner"),
        ));
        assert!(layout.validate().is_err());
    }

    #[test]
    fn viewport_rect_reports_full_and_aspect() {
        let full = UiViewportRect::full(1280.0, 720.0);
        assert!(full.is_full(1280.0, 720.0));
        assert_eq!(full.aspect(), Some(1280.0 / 720.0));
        let inset = UiViewportRect::from_rect(UiRect::new(200.0, 0.0, 1080.0, 600.0));
        assert!(!inset.is_full(1280.0, 720.0));
        assert_eq!(inset.aspect(), Some(1.8));
    }

    #[test]
    fn splitter_press_and_release_do_not_deadlock() {
        let mut world = World::new();
        let state = UiDockState {
            enabled: true,
            regions: UiDockRegions {
                splitters: vec![UiDockSplitter {
                    path: Vec::new(),
                    axis: UiDockAxis::Horizontal,
                    rect: UiRect::new(97.0, 0.0, 6.0, 600.0),
                    ratio: 0.5,
                    total: 600.0,
                    min_ratio: 0.1,
                    max_ratio: 0.9,
                }],
                ..Default::default()
            },
            ..Default::default()
        };
        world.insert_resource(state);

        let mut input = UiInputState {
            pointer: UiPoint::new(100.0, 300.0),
            primary_pressed: true,
            primary_down: true,
            ..Default::default()
        };
        interact(&mut world, &input);
        assert!(matches!(
            world.get_resource::<UiDockState>().unwrap().drag,
            Some(DockDrag::Splitter { .. })
        ));

        input.primary_pressed = false;
        input.primary_down = false;
        input.primary_released = true;
        interact(&mut world, &input);
        assert!(world.get_resource::<UiDockState>().unwrap().drag.is_none());
    }

    #[test]
    fn splitter_cursors_follow_the_axis_and_survive_a_drag() {
        let mut world = World::new();
        world.insert_resource(UiDockState {
            enabled: true,
            regions: UiDockRegions {
                splitters: vec![
                    UiDockSplitter {
                        path: Vec::new(),
                        axis: UiDockAxis::Horizontal,
                        rect: UiRect::new(97.0, 0.0, 6.0, 600.0),
                        ratio: 0.5,
                        total: 600.0,
                        min_ratio: 0.1,
                        max_ratio: 0.9,
                    },
                    UiDockSplitter {
                        path: Vec::new(),
                        axis: UiDockAxis::Vertical,
                        rect: UiRect::new(0.0, 297.0, 600.0, 6.0),
                        ratio: 0.5,
                        total: 600.0,
                        min_ratio: 0.1,
                        max_ratio: 0.9,
                    },
                ],
                ..Default::default()
            },
            ..Default::default()
        });

        assert_eq!(
            hover_splitter_cursor(&world, UiPoint::new(100.0, 300.0)),
            Some(UiCursorIcon::ResizeHorizontal)
        );
        assert_eq!(
            hover_splitter_cursor(&world, UiPoint::new(300.0, 300.0)),
            Some(UiCursorIcon::ResizeVertical)
        );
        assert_eq!(
            hover_splitter_cursor(&world, UiPoint::new(10.0, 10.0)),
            None
        );

        interact(
            &mut world,
            &UiInputState {
                pointer: UiPoint::new(100.0, 300.0),
                primary_pressed: true,
                primary_down: true,
                ..Default::default()
            },
        );
        assert_eq!(
            active_splitter_cursor(&world),
            Some(UiCursorIcon::ResizeHorizontal)
        );
        assert_eq!(
            hover_splitter_cursor(&world, UiPoint::new(10.0, 10.0)),
            None
        );

        world.get_resource_mut::<UiDockState>().unwrap().enabled = false;
        assert_eq!(
            hover_splitter_cursor(&world, UiPoint::new(100.0, 300.0)),
            None
        );
    }

    #[test]
    fn closing_a_floating_viewport_reopens_it_floating() {
        let mut state = UiDockState::new(UiDockLayout::default());
        state.floating_viewport = true;
        let rect = UiRect::new(100.0, 80.0, 640.0, 480.0);
        state.float_viewport(rect);
        assert!(state.viewport_open());
        state.close_viewport();
        assert!(!state.viewport_open());
        assert_eq!(state.layout.viewport_mode, UiViewportMode::Closed);
        state.open_viewport();
        assert_eq!(
            state.layout.viewport_mode,
            UiViewportMode::Floating { rect }
        );
        assert!(state.viewport_open());
    }

    #[test]
    fn tab_drags_highlight_the_drop_target() {
        let mut world = World::new();
        crate::init(&mut world);
        let mut root = crate::UiDocumentNode::new("dock_host")
            .layout(crate::UiLayout::column().size(1200.0, 800.0))
            .style(crate::UiStyle::default());
        root.view = Some(crate::UiView::new(1200.0, 800.0));
        crate::UiBuilder::new()
            .root(root)
            .build(&mut world)
            .unwrap();

        let state = UiDockState {
            enabled: true,
            host: Some("dock_host".into()),
            layout: UiDockLayout::new(UiDockNode::split_with(
                UiDockAxis::Horizontal,
                0.5,
                UiDockNode::tabs(["outliner"]),
                UiDockNode::viewport(),
            )),
            ..Default::default()
        };
        world.insert_resource(state);
        apply(&mut world);

        if let Some(mut state) = world.get_resource_mut::<UiDockState>() {
            state.tab_drag = Some(TabDrag {
                path: vec![0],
                from: 0,
                window: "outliner".into(),
                start: UiPoint::new(10.0, 10.0),
                current: UiPoint::new(1196.0, 400.0),
                moved: true,
            });
        }
        apply(&mut world);
        assert_eq!(overlay_visible(&world), Some(true));

        // A held no-dock modifier hides the drop highlight.
        if let Some(mut state) = world.get_resource_mut::<UiDockState>() {
            state.suppress_dock = true;
        }
        apply(&mut world);
        assert_eq!(overlay_visible(&world), Some(false));

        if let Some(mut state) = world.get_resource_mut::<UiDockState>() {
            state.suppress_dock = false;
        }
        apply(&mut world);
        assert_eq!(overlay_visible(&world), Some(true));

        // A locked window never advertises a dock target.
        if let Some(mut state) = world.get_resource_mut::<UiDockState>() {
            state.layout.set_locked("outliner".into(), true);
        }
        apply(&mut world);
        assert_eq!(overlay_visible(&world), Some(false));
    }

    fn overlay_visible(world: &World) -> Option<bool> {
        let entity = world
            .get_resource::<UiForest>()?
            .find(&"__dock_drop_overlay".into())?;
        world
            .get_component_store::<UiStyle>()?
            .get_component(entity.index)?
            .visible
    }

    #[test]
    fn window_at_blocks_open_popups_and_dock_strips() {
        use crate::node::{UiComputed, UiNode};
        use crate::widgets::{UiWidget, UiWidgetSpec};

        let mut world = World::new();
        let entity = world.spawn_entity();
        world
            .attach_component(&entity, UiNode::new("menu_popup"))
            .unwrap();
        world
            .attach_component(&entity, UiWidget::new(UiWidgetSpec::Menu { open: true }))
            .unwrap();
        world
            .attach_component(
                &entity,
                UiComputed {
                    rect: UiRect::new(100.0, 100.0, 160.0, 120.0),
                    content: UiRect::new(100.0, 100.0, 160.0, 120.0),
                    clip: None,
                    z_index: 1_000_000,
                    visible: true,
                },
            )
            .unwrap();
        assert_eq!(
            window_at(&world, UiPoint::new(140.0, 140.0)),
            Some(UiId::from("menu_popup"))
        );
        assert_eq!(window_at(&world, UiPoint::new(10.0, 10.0)), None);

        let dropdown = world.spawn_entity();
        world
            .attach_component(&dropdown, UiNode::new("open_dropdown"))
            .unwrap();
        world
            .attach_component(
                &dropdown,
                UiWidget::new(UiWidgetSpec::Dropdown {
                    options: vec!["Off".into(), "On".into()],
                    selected: 0,
                    open: true,
                }),
            )
            .unwrap();
        world
            .attach_component(
                &dropdown,
                UiComputed {
                    rect: UiRect::new(300.0, 200.0, 120.0, 72.0),
                    content: UiRect::new(300.0, 200.0, 120.0, 72.0),
                    clip: None,
                    z_index: 2_000_000,
                    visible: true,
                },
            )
            .unwrap();
        assert_eq!(
            window_at(&world, UiPoint::new(340.0, 240.0)),
            Some(UiId::from("open_dropdown"))
        );
    }

    #[test]
    fn floating_viewport_window_follows_the_mode() {
        let mut world = World::new();
        crate::init(&mut world);
        let root = crate::UiDocumentNode::new("dock_host")
            .layout(crate::UiLayout::column().size(1200.0, 800.0))
            .style(crate::UiStyle::default());
        let mut root = root;
        root.view = Some(crate::UiView::new(1200.0, 800.0));
        crate::UiBuilder::new()
            .root(root)
            .build(&mut world)
            .unwrap();

        let state = UiDockState {
            enabled: true,
            floating_viewport: true,
            host: Some("dock_host".into()),
            layout: UiDockLayout {
                viewport_mode: UiViewportMode::Floating {
                    rect: UiRect::new(100.0, 80.0, 640.0, 480.0),
                },
                ..Default::default()
            },
            ..Default::default()
        };
        world.insert_resource(state);

        apply(&mut world);
        let forest = world.get_resource::<UiForest>().unwrap();
        let window = forest
            .find(&UiId::from(FLOATING_VIEWPORT_WINDOW))
            .expect("floating viewport window");
        assert!(forest.find(&UiId::from(FLOATING_VIEWPORT_BODY)).is_some());
        drop(forest);
        let widgets = world.get_component_store::<UiWidget>().unwrap();
        let open = widgets
            .get_component(window.index)
            .and_then(|widget| match &widget.spec {
                UiWidgetSpec::FloatingWindow { open, .. } => Some(*open),
                _ => None,
            });
        drop(widgets);
        assert_eq!(open, Some(true));

        if let Some(mut state) = world.get_resource_mut::<UiDockState>() {
            state.layout.viewport_mode = UiViewportMode::Closed;
        }
        apply(&mut world);
        let widgets = world.get_component_store::<UiWidget>().unwrap();
        let open = widgets
            .get_component(window.index)
            .and_then(|widget| match &widget.spec {
                UiWidgetSpec::FloatingWindow { open, .. } => Some(*open),
                _ => None,
            });
        assert_eq!(open, Some(false));
    }

    #[test]
    fn tab_press_and_release_do_not_deadlock() {
        let mut world = World::new();
        let state = UiDockState {
            enabled: true,
            regions: UiDockRegions {
                leaves: vec![UiDockRegion {
                    path: Vec::new(),
                    rect: UiRect::new(0.0, 0.0, 400.0, 300.0),
                    tabs: vec!["first".into(), "second".into()],
                    active: 0,
                    is_viewport: false,
                    viewport_active: false,
                }],
                ..Default::default()
            },
            ..Default::default()
        };
        world.insert_resource(state);

        let mut input = UiInputState {
            pointer: UiPoint::new(20.0, 10.0),
            primary_pressed: true,
            primary_down: true,
            ..Default::default()
        };
        interact(&mut world, &input);
        assert!(
            world
                .get_resource::<UiDockState>()
                .unwrap()
                .tab_drag
                .is_some()
        );

        input.primary_pressed = false;
        input.primary_released = true;
        interact(&mut world, &input);
        assert!(
            world
                .get_resource::<UiDockState>()
                .unwrap()
                .tab_drag
                .is_none()
        );
    }

    #[test]
    fn middle_click_closes_a_docked_tab() {
        let mut world = World::new();
        let state = UiDockState {
            enabled: true,
            layout: UiDockLayout::new(UiDockNode::tabs(["first", "second"])),
            regions: UiDockRegions {
                leaves: vec![UiDockRegion {
                    path: Vec::new(),
                    rect: UiRect::new(0.0, 0.0, 400.0, 300.0),
                    tabs: vec!["first".into(), "second".into()],
                    active: 0,
                    is_viewport: false,
                    viewport_active: false,
                }],
                ..Default::default()
            },
            ..Default::default()
        };
        world.insert_resource(state);

        let input = UiInputState {
            pointer: UiPoint::new(20.0, 10.0),
            middle_pressed: true,
            middle_down: true,
            ..Default::default()
        };
        interact(&mut world, &input);

        let state = world.get_resource::<UiDockState>().unwrap();
        assert!(
            state.tab_drag.is_none(),
            "middle click must not drag the tab"
        );
        assert!(state.layout_dirty);
        assert_eq!(state.layout.windows(), vec![UiId::from("second")]);
        assert_eq!(state.closed_windows(), [UiId::from("first")]);
    }

    #[test]
    fn middle_click_closes_the_window_not_just_the_tab() {
        let mut world = World::new();
        crate::init(&mut world);
        let mut root = crate::UiDocumentNode::new("dock_host")
            .layout(crate::UiLayout::column().size(400.0, 300.0))
            .style(crate::UiStyle::default());
        root.view = Some(crate::UiView::new(400.0, 300.0));
        for (id, title) in [("first", "First"), ("second", "Second")] {
            root.children.push(
                crate::UiDocumentNode::new(id)
                    .layout(crate::UiLayout::default().absolute().size(200.0, 150.0))
                    .widget(UiWidgetSpec::FloatingWindow {
                        title: title.to_string(),
                        open: true,
                    })
                    .style(crate::UiStyle::default()),
            );
        }
        crate::UiBuilder::new()
            .root(root)
            .build(&mut world)
            .unwrap();

        let state = UiDockState {
            enabled: true,
            host: Some("dock_host".into()),
            layout: UiDockLayout::new(UiDockNode::tabs(["first", "second"])),
            ..Default::default()
        };
        world.insert_resource(state);
        apply(&mut world);

        let input = UiInputState {
            pointer: UiPoint::new(50.0, 10.0),
            middle_pressed: true,
            middle_down: true,
            ..Default::default()
        };
        interact(&mut world, &input);

        let first = world
            .get_resource::<UiForest>()
            .unwrap()
            .find(&"first".into())
            .expect("first window");
        let widgets = world.get_component_store::<UiWidget>().unwrap();
        let open = match &widgets
            .get_component(first.index)
            .expect("first widget")
            .spec
        {
            UiWidgetSpec::FloatingWindow { open, .. } => *open,
            _ => panic!("first is not a floating window"),
        };
        drop(widgets);
        assert!(!open, "closing a tab must close its window");
        let styles = world.get_component_store::<UiStyle>().unwrap();
        assert_eq!(
            styles
                .get_component(first.index)
                .expect("first style")
                .visible,
            Some(false)
        );
    }

    #[test]
    fn middle_click_closes_the_viewport_tab() {
        let mut world = World::new();
        let state = UiDockState {
            enabled: true,
            regions: UiDockRegions {
                leaves: vec![UiDockRegion {
                    path: Vec::new(),
                    rect: UiRect::new(0.0, 0.0, 400.0, 300.0),
                    tabs: vec![viewport_id()],
                    active: 0,
                    is_viewport: true,
                    viewport_active: true,
                }],
                ..Default::default()
            },
            ..Default::default()
        };
        world.insert_resource(state);

        let input = UiInputState {
            pointer: UiPoint::new(20.0, 10.0),
            middle_pressed: true,
            middle_down: true,
            ..Default::default()
        };
        interact(&mut world, &input);

        let state = world.get_resource::<UiDockState>().unwrap();
        assert!(state.saved_viewport.is_some());
        assert_eq!(state.layout.viewport_mode, UiViewportMode::Closed);
        assert!(!state.layout.has_viewport());
    }

    #[test]
    fn middle_click_outside_a_tab_strip_does_nothing() {
        let mut world = World::new();
        let state = UiDockState {
            enabled: true,
            layout: UiDockLayout::new(UiDockNode::tabs(["first", "second"])),
            regions: UiDockRegions {
                leaves: vec![UiDockRegion {
                    path: Vec::new(),
                    rect: UiRect::new(0.0, 0.0, 400.0, 300.0),
                    tabs: vec!["first".into(), "second".into()],
                    active: 0,
                    is_viewport: false,
                    viewport_active: false,
                }],
                ..Default::default()
            },
            ..Default::default()
        };
        world.insert_resource(state);

        let input = UiInputState {
            pointer: UiPoint::new(20.0, 200.0),
            middle_pressed: true,
            middle_down: true,
            ..Default::default()
        };
        interact(&mut world, &input);

        let state = world.get_resource::<UiDockState>().unwrap();
        assert!(!state.layout_dirty);
        assert_eq!(
            state.layout.windows(),
            vec![UiId::from("first"), UiId::from("second")]
        );
    }

    #[test]
    fn tab_close_button_closes_the_tab() {
        let mut world = World::new();
        let bounds = UiRect::new(0.0, 0.0, 400.0, TAB_STRIP_HEIGHT);
        let mut state = UiDockState {
            enabled: true,
            layout: UiDockLayout::new(UiDockNode::tabs(["a", "b"])),
            ..Default::default()
        };
        state.regions = state.layout.regions(bounds);
        world.insert_resource(state);

        let close = tab_close_rect(bounds, 2, 0).expect("close button");
        let input = UiInputState {
            pointer: UiPoint::new(close.x + close.width * 0.5, close.y + close.height * 0.5),
            primary_pressed: true,
            primary_down: true,
            ..Default::default()
        };
        interact(&mut world, &input);

        let state = world.get_resource::<UiDockState>().unwrap();
        assert!(!state.layout.contains(&"a".into()));
        assert!(state.layout.contains(&"b".into()));
        assert!(state.tab_drag.is_none());
    }

    #[test]
    fn viewport_tab_close_button_closes_the_viewport() {
        let mut world = World::new();
        let bounds = UiRect::new(0.0, 0.0, 400.0, TAB_STRIP_HEIGHT);
        let mut state = UiDockState {
            enabled: true,
            layout: UiDockLayout::new(UiDockNode::tabs([viewport_id(), "a".into()])),
            ..Default::default()
        };
        state.regions = state.layout.regions(bounds);
        world.insert_resource(state);

        let close = tab_close_rect(bounds, 2, 0).expect("close button");
        let input = UiInputState {
            pointer: UiPoint::new(close.x + close.width * 0.5, close.y + close.height * 0.5),
            primary_pressed: true,
            primary_down: true,
            ..Default::default()
        };
        interact(&mut world, &input);

        let state = world.get_resource::<UiDockState>().unwrap();
        assert!(!state.layout.has_viewport());
        assert_eq!(state.layout.viewport_mode, UiViewportMode::Closed);
    }

    #[test]
    fn single_window_title_close_button_closes_it() {
        let mut world = World::new();
        crate::init(&mut world);
        dock_host(&mut world, [floating_window("solo", "Solo")]);
        world.insert_resource(UiDockState {
            enabled: true,
            host: Some("dock_host".into()),
            layout: UiDockLayout::new(UiDockNode::leaf("solo")),
            ..Default::default()
        });

        let mut measure = crate::UiFallbackTextMeasure;
        crate::update(&mut world, &mut measure);

        let entity = window_entity(&world, "solo");
        let close = window_close_rect(window_rect(&world, "solo"));
        let input = UiInputState {
            pointer: UiPoint::new(close.x + close.width * 0.5, close.y + close.height * 0.5),
            primary_pressed: true,
            primary_down: true,
            ..Default::default()
        };
        interact(&mut world, &input);

        let state = world.get_resource::<UiDockState>().unwrap();
        assert!(!state.layout.contains(&"solo".into()));
        drop(state);

        assert!(
            !window_open(&world, entity),
            "the title-bar close button must close the window"
        );
        let styles = world.get_component_store::<UiStyle>().unwrap();
        assert_eq!(
            styles
                .get_component(entity.index)
                .expect("solo style")
                .visible,
            Some(false)
        );
    }

    #[test]
    fn floating_window_close_button_works_without_docking() {
        let mut world = World::new();
        crate::init(&mut world);
        dock_host(&mut world, [floating_window("solo", "Solo")]);

        let mut measure = crate::UiFallbackTextMeasure;
        crate::update(&mut world, &mut measure);

        let entity = window_entity(&world, "solo");
        let close = window_close_rect(window_rect(&world, "solo"));
        world.insert_resource(UiInputState {
            pointer: UiPoint::new(close.x + close.width * 0.5, close.y + close.height * 0.5),
            primary_pressed: true,
            primary_down: true,
            ..Default::default()
        });
        crate::update(&mut world, &mut measure);

        let state = world.get_resource::<UiDockState>().unwrap();
        assert!(
            !state.enabled,
            "this test covers the docking-disabled fast path"
        );
        assert_eq!(state.closed_windows(), [UiId::from("solo")]);
        drop(state);
        assert!(
            !window_open(&world, entity),
            "the close button must work without docking"
        );

        // The next frame must not reopen the window.
        world.insert_resource(UiInputState::default());
        crate::update(&mut world, &mut measure);
        assert!(!window_open(&world, entity));
    }

    #[test]
    fn tabbed_window_content_corner_is_not_a_close_button() {
        let mut world = World::new();
        crate::init(&mut world);
        dock_host(
            &mut world,
            [
                floating_window("first", "First"),
                floating_window("second", "Second"),
            ],
        );
        world.insert_resource(UiDockState {
            enabled: true,
            host: Some("dock_host".into()),
            layout: UiDockLayout::new(UiDockNode::tabs(["first", "second"])),
            ..Default::default()
        });

        let mut measure = crate::UiFallbackTextMeasure;
        crate::update(&mut world, &mut measure);

        let hidden_close = window_close_rect(window_rect(&world, "first"));
        let input = UiInputState {
            pointer: UiPoint::new(
                hidden_close.x + hidden_close.width * 0.5,
                hidden_close.y + hidden_close.height * 0.5,
            ),
            primary_pressed: true,
            primary_down: true,
            ..Default::default()
        };
        interact(&mut world, &input);

        let state = world.get_resource::<UiDockState>().unwrap();
        assert!(state.closed_windows().is_empty());
        assert!(state.tab_drag.is_none());
        assert!(state.layout.contains(&"first".into()));
        assert!(state.layout.contains(&"second".into()));
    }

    #[test]
    fn only_floating_windows_show_the_dock_lock() {
        let mut world = World::new();
        crate::init(&mut world);
        let mut root = crate::UiDocumentNode::new("lock_root")
            .layout(crate::UiLayout::column().size(600.0, 400.0))
            .child(crate::UiDocumentNode::new("panel"));
        root.view = Some(crate::UiView::new(600.0, 400.0));
        crate::UiBuilder::new()
            .root(root)
            .build(&mut world)
            .unwrap();
        world.insert_resource(UiDockState {
            enabled: true,
            ..Default::default()
        });

        let window: UiId = "panel".into();
        assert!(dock_lock_visible(&world, &window));

        if let Some(mut state) = world.get_resource_mut::<UiDockState>() {
            assert!(state.set_non_dockable(window.clone(), true));
        }
        assert!(!dock_lock_visible(&world, &window));
        if let Some(mut state) = world.get_resource_mut::<UiDockState>() {
            assert!(state.set_non_dockable(window.clone(), false));
        }
        assert!(dock_lock_visible(&world, &window));

        let entity = world
            .get_resource::<UiForest>()
            .unwrap()
            .find(&window)
            .unwrap();
        let _ = world.attach_component(&entity, UiDocked);
        assert!(!dock_lock_visible(&world, &window));

        if let Some(mut state) = world.get_resource_mut::<UiDockState>() {
            state.enabled = false;
        }
        assert!(!dock_lock_visible(
            &world,
            &UiId::from(FLOATING_VIEWPORT_WINDOW)
        ));
    }

    #[test]
    fn locks_round_trip_through_ron() {
        let mut layout = UiDockLayout::default();
        assert!(layout.set_locked("outliner".into(), true));
        assert!(layout.set_locked("timeline".into(), true));
        assert!(!layout.set_locked("outliner".into(), true));
        assert!(layout.is_locked(&"outliner".into()));

        let source = layout.to_ron().unwrap();
        let restored = UiDockLayout::from_ron(&source).unwrap();
        assert_eq!(restored.locked_windows(), layout.locked_windows());
        assert!(restored.is_locked(&"timeline".into()));
        assert!(!restored.is_locked(&"inspector".into()));
    }

    #[test]
    fn duplicate_locks_are_rejected() {
        let layout = UiDockLayout {
            locked: vec!["outliner".into(), "outliner".into()],
            ..Default::default()
        };
        assert!(layout.validate().is_err());
    }

    #[test]
    fn pruning_drops_locks_for_unknown_windows() {
        let mut layout = UiDockLayout::new(UiDockNode::tabs(["outliner", "timeline"]));
        layout.set_locked("outliner".into(), true);
        layout.set_locked("gone".into(), true);
        let keep: HashSet<UiId> = ["outliner", "timeline"]
            .into_iter()
            .map(UiId::from)
            .collect();
        assert!(layout.prune_windows(&keep));
        assert!(layout.is_locked(&"outliner".into()));
        assert!(!layout.is_locked(&"gone".into()));
    }

    #[test]
    fn no_dock_modifiers_default_to_every_modifier() {
        let state = UiDockState::default();
        for modifiers in [
            UiModifiers {
                shift: true,
                ..Default::default()
            },
            UiModifiers {
                ctrl: true,
                ..Default::default()
            },
            UiModifiers {
                alt: true,
                ..Default::default()
            },
            UiModifiers {
                super_key: true,
                ..Default::default()
            },
        ] {
            assert!(state.dock_suppressed(modifiers));
        }
        assert!(!state.dock_suppressed(UiModifiers::default()));

        let state = UiDockState {
            no_dock_modifiers: UiModifiers {
                ctrl: true,
                ..Default::default()
            },
            ..Default::default()
        };
        assert!(!state.dock_suppressed(UiModifiers {
            shift: true,
            ..Default::default()
        }));
        assert!(state.dock_suppressed(UiModifiers {
            ctrl: true,
            ..Default::default()
        }));
    }

    fn drop_world(locked: bool, suppressed: bool) -> World {
        let mut world = World::new();
        crate::init(&mut world);
        let mut state = UiDockState::new(UiDockLayout::default());
        if locked {
            state.layout.set_locked("outliner".into(), true);
        }
        state.suppress_dock = suppressed;
        world.insert_resource(state);
        world
    }

    fn drop_over_the_viewport_edge(world: &mut World) {
        apply_drop(
            world,
            &"outliner".into(),
            DropTarget::Viewport(UiDockSide::Right),
            bounds(),
            UiPoint::new(bounds().x + bounds().width - 10.0, 300.0),
        );
    }

    #[test]
    fn unlocked_windows_dock_after_a_drop() {
        let mut world = drop_world(false, false);
        drop_over_the_viewport_edge(&mut world);
        assert!(
            world
                .get_resource::<UiDockState>()
                .unwrap()
                .layout
                .contains(&"outliner".into())
        );
    }

    #[test]
    fn locked_windows_stay_floating_after_a_drop() {
        let mut world = drop_world(true, false);
        drop_over_the_viewport_edge(&mut world);
        let state = world.get_resource::<UiDockState>().unwrap();
        assert!(!state.layout.contains(&"outliner".into()));
        assert!(state.layout.is_locked(&"outliner".into()));
    }

    #[test]
    fn non_dockable_windows_stay_floating_after_a_drop() {
        let mut world = drop_world(false, false);
        {
            let mut state = world.get_resource_mut::<UiDockState>().unwrap();
            let window = UiId::from("outliner");
            assert!(state.set_non_dockable(window.clone(), true));
            assert!(!state.set_non_dockable(window.clone(), true));
            assert!(state.is_non_dockable(&window));
            assert!(state.dock_locked(&window));
            assert!(!state.layout.is_locked(&window));
        }
        drop_over_the_viewport_edge(&mut world);
        let state = world.get_resource::<UiDockState>().unwrap();
        assert!(!state.layout.contains(&"outliner".into()));
        assert!(state.is_non_dockable(&"outliner".into()));
        assert!(!state.layout.is_locked(&"outliner".into()));
    }

    #[test]
    fn held_no_dock_modifiers_keep_windows_floating() {
        let mut world = drop_world(false, true);
        drop_over_the_viewport_edge(&mut world);
        assert!(
            !world
                .get_resource::<UiDockState>()
                .unwrap()
                .layout
                .contains(&"outliner".into())
        );
    }

    /// World with a dock host, one free-floating window, and `layout`.
    fn floating_dock_world(layout: UiDockLayout, window: UiRect) -> World {
        let mut world = World::new();
        crate::init(&mut world);
        let mut root = crate::UiDocumentNode::new("dock_host")
            .layout(crate::UiLayout::column().size(1280.0, 720.0))
            .style(crate::UiStyle::default())
            .child(
                crate::UiDocumentNode::new("float")
                    .widget(UiWidgetSpec::FloatingWindow {
                        title: "Float".to_string(),
                        open: true,
                    })
                    .layout(
                        UiLayout::default()
                            .absolute()
                            .size(window.width, window.height)
                            .inset(UiEdges {
                                left: UiDimension::Length(window.x),
                                right: UiDimension::Auto,
                                top: UiDimension::Length(window.y),
                                bottom: UiDimension::Auto,
                            }),
                    ),
            );
        root.view = Some(crate::UiView::new(1280.0, 720.0));
        crate::UiBuilder::new()
            .root(root)
            .build(&mut world)
            .unwrap();
        world.insert_resource(UiDockState {
            enabled: true,
            host: Some("dock_host".into()),
            layout,
            ..Default::default()
        });
        let mut text = crate::UiFallbackTextMeasure;
        crate::update(&mut world, &mut text);
        world
    }

    fn press(world: &mut World, point: UiPoint) {
        world.insert_resource(UiInputState {
            pointer: point,
            primary_pressed: true,
            primary_down: true,
            ..Default::default()
        });
        let mut text = crate::UiFallbackTextMeasure;
        crate::update(world, &mut text);
    }

    fn window_drag(state: &UiDockState) -> Option<&UiId> {
        match &state.drag {
            Some(DockDrag::Window { window, .. }) => Some(window),
            _ => None,
        }
    }

    #[test]
    fn floating_title_press_beats_a_splitter() {
        let layout = UiDockLayout::new(UiDockNode::split_with(
            UiDockAxis::Horizontal,
            0.5,
            UiDockNode::leaf("outliner"),
            UiDockNode::viewport(),
        ));
        let mut world = floating_dock_world(layout, UiRect::new(560.0, 10.0, 200.0, 200.0));
        press(&mut world, UiPoint::new(600.0, 20.0));
        let state = world.get_resource::<UiDockState>().unwrap();
        assert_eq!(window_drag(&state), Some(&UiId::from("float")));
    }

    #[test]
    fn floating_title_press_beats_the_viewport_tab_strip() {
        let mut world = floating_dock_world(
            UiDockLayout::default(),
            UiRect::new(100.0, 0.0, 200.0, 200.0),
        );
        press(&mut world, UiPoint::new(150.0, 16.0));
        let state = world.get_resource::<UiDockState>().unwrap();
        assert!(state.tab_drag.is_none());
        assert_eq!(window_drag(&state), Some(&UiId::from("float")));
    }

    #[test]
    fn drops_never_resolve_through_a_floating_window() {
        let layout = UiDockLayout::new(UiDockNode::split_with(
            UiDockAxis::Horizontal,
            0.2,
            UiDockNode::leaf("outliner"),
            UiDockNode::viewport(),
        ));
        let world = floating_dock_world(layout, UiRect::new(560.0, 10.0, 720.0, 200.0));
        let regions = world
            .get_resource::<UiDockState>()
            .unwrap()
            .layout
            .regions(bounds());
        // The dragged window itself is transparent to its own drop; any other
        // floating window in front of the dock tree is not.
        let dragging: UiId = "dragged".into();

        // Over the window, away from the game-window edge: no dock target.
        assert_eq!(
            drop_target(
                &world,
                &regions,
                bounds(),
                UiPoint::new(660.0, 110.0),
                &dragging
            ),
            DropTarget::Float
        );
        // The game-window edge stays reachable through the window.
        assert_eq!(
            drop_target(
                &world,
                &regions,
                bounds(),
                UiPoint::new(1270.0, 110.0),
                &dragging
            ),
            DropTarget::Root(UiDockSide::Right)
        );
        // A visible panel still receives the window as a tab.
        assert_eq!(
            drop_target(
                &world,
                &regions,
                bounds(),
                UiPoint::new(120.0, 400.0),
                &dragging
            ),
            DropTarget::Leaf(vec![0])
        );
    }

    #[test]
    fn drop_overlay_paints_above_floating_windows() {
        let mut world = floating_dock_world(
            UiDockLayout::default(),
            UiRect::new(300.0, 100.0, 400.0, 300.0),
        );
        if let Some(mut state) = world.get_resource_mut::<UiDockState>() {
            state.drag = Some(DockDrag::Window {
                window: "float".into(),
                start: UiPoint::new(400.0, 120.0),
                origin: UiPoint::new(300.0, 100.0),
                size: (400.0, 300.0),
                current: UiPoint::new(700.0, 400.0),
                moved: true,
            });
        }
        world.insert_resource(UiInputState {
            pointer: UiPoint::new(700.0, 400.0),
            primary_down: true,
            ..Default::default()
        });
        let mut text = crate::UiFallbackTextMeasure;
        crate::update(&mut world, &mut text);

        let (overlay, window) = {
            let forest = world.get_resource::<UiForest>().unwrap();
            (
                forest
                    .find(&"__dock_drop_overlay".into())
                    .expect("drop overlay"),
                forest.find(&"float".into()).expect("floating window"),
            )
        };
        let computed = world
            .get_component_store::<crate::node::UiComputed>()
            .unwrap();
        let overlay_z = computed.get_component(overlay.index).unwrap().z_index;
        let window_z = computed.get_component(window.index).unwrap().z_index;
        drop(computed);
        assert!(overlay_z > window_z);
        let interaction = world
            .get_component_store::<UiInteraction>()
            .unwrap()
            .get_component(overlay.index)
            .copied()
            .unwrap();
        assert!(interaction.disabled);
        assert_eq!(overlay_visible(&world), Some(true));
    }

    #[test]
    fn a_viewport_edge_drop_falls_back_to_the_game_window_edge() {
        let mut world = World::new();
        crate::init(&mut world);
        let state = UiDockState::new(UiDockLayout::new(UiDockNode::leaf("outliner")));
        world.insert_resource(state);
        apply_drop(
            &mut world,
            &"inspector".into(),
            DropTarget::Viewport(UiDockSide::Right),
            bounds(),
            UiPoint::new(1270.0, 300.0),
        );
        assert!(
            world
                .get_resource::<UiDockState>()
                .unwrap()
                .layout
                .contains(&"inspector".into())
        );
    }

    #[test]
    fn a_lost_mouse_up_cancels_the_drag() {
        let mut world = drop_world(false, false);
        if let Some(mut state) = world.get_resource_mut::<UiDockState>() {
            state.drag = Some(DockDrag::Window {
                window: "outliner".into(),
                start: UiPoint::new(10.0, 10.0),
                origin: UiPoint::new(10.0, 10.0),
                size: (200.0, 200.0),
                current: UiPoint::new(40.0, 40.0),
                moved: true,
            });
        }
        // No press, no release, and no button held: the grab was lost.
        interact(&mut world, &UiInputState::default());
        assert!(world.get_resource::<UiDockState>().unwrap().drag.is_none());
    }

    #[test]
    fn dragging_a_viewport_tab_out_floats_it_and_removes_the_tab() {
        let mut world = World::new();
        crate::init(&mut world);
        let mut root = crate::UiDocumentNode::new("dock_host")
            .layout(crate::UiLayout::column().size(1200.0, 800.0))
            .style(crate::UiStyle::default())
            .child(crate::UiDocumentNode::new("outliner"));
        root.view = Some(crate::UiView::new(1200.0, 800.0));
        crate::UiBuilder::new()
            .root(root)
            .build(&mut world)
            .unwrap();
        world.insert_resource(UiDockState {
            enabled: true,
            floating_viewport: true,
            host: Some("dock_host".into()),
            layout: UiDockLayout::new(UiDockNode::tabs([VIEWPORT_WINDOW, "outliner"])),
            ..Default::default()
        });
        apply(&mut world);

        // Release the viewport tab over the detached window's drop-out zone.
        if let Some(mut state) = world.get_resource_mut::<UiDockState>() {
            state.tab_drag = Some(TabDrag {
                path: Vec::new(),
                from: 0,
                window: VIEWPORT_WINDOW.into(),
                start: UiPoint::new(10.0, 10.0),
                current: UiPoint::new(600.0, 400.0),
                moved: true,
            });
        }
        interact(
            &mut world,
            &UiInputState {
                pointer: UiPoint::new(600.0, 400.0),
                primary_released: true,
                ..Default::default()
            },
        );

        let state = world.get_resource::<UiDockState>().unwrap();
        assert!(!state.layout.has_viewport());
        assert!(matches!(
            state.layout.viewport_mode,
            UiViewportMode::Floating { .. }
        ));
        assert_eq!(state.layout.windows(), vec![UiId::from("outliner")]);
        drop(state);

        // The remaining panel takes the whole leaf and loses its tab strip.
        apply(&mut world);
        assert!(
            world
                .get_resource::<UiForest>()
                .unwrap()
                .find(&"__dock_tabs:root".into())
                .is_none()
        );
        let outliner = window_entity(&world, "outliner");
        assert!(
            world
                .get_component_store::<UiDockTabbed>()
                .is_none_or(|store| store.get_component(outliner.index).is_none())
        );
    }
}
