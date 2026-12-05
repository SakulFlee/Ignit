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
use serde::{Deserialize, Serialize};

use crate::forest::UiForest;
use crate::geometry::{UiPoint, UiRect};
use crate::id::UiId;
use crate::input::UiInputState;
use crate::layout::{UiDimension, UiEdges, UiLayout};
use crate::node::{UiDirty, UiInteraction, UiNode, UiView};
use crate::style::{UiColor, UiStyle};
use crate::widgets::{UiWidget, UiWidgetSpec};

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
    pub fn is_horizontal(self) -> bool {
        matches!(self, Self::Horizontal)
    }
}

/// Side used when docking a window next to a leaf.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UiDockSide {
    Left,
    Right,
    Top,
    Bottom,
    /// Add the window to the existing leaf as an inactive tab.
    Center,
}

impl UiDockSide {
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
    Split {
        axis: UiDockAxis,
        /// Share of the first child, clamped while laying out.
        ratio: f32,
        first: Box<UiDockNode>,
        second: Box<UiDockNode>,
    },
    Tabs {
        /// Active tab index. Out-of-range values fall back to the first tab.
        active: usize,
        tabs: Vec<UiId>,
    },
    Leaf {
        /// `None` is the scene/game viewport.
        window: Option<UiId>,
    },
}

impl Default for UiDockNode {
    fn default() -> Self {
        Self::Leaf { window: None }
    }
}

impl UiDockNode {
    pub fn split(axis: UiDockAxis, ratio: f32) -> Self {
        Self::Split {
            axis,
            ratio,
            first: Box::new(Self::default()),
            second: Box::new(Self::default()),
        }
    }

    pub fn split_with(axis: UiDockAxis, ratio: f32, first: UiDockNode, second: UiDockNode) -> Self {
        Self::Split {
            axis,
            ratio,
            first: Box::new(first),
            second: Box::new(second),
        }
    }

    pub fn leaf(window: impl Into<UiId>) -> Self {
        Self::Leaf {
            window: Some(window.into()),
        }
    }

    pub fn viewport() -> Self {
        Self::Leaf { window: None }
    }

    pub fn tabs(tabs: impl IntoIterator<Item = impl Into<UiId>>) -> Self {
        Self::Tabs {
            active: 0,
            tabs: tabs.into_iter().map(Into::into).collect(),
        }
    }

    pub fn is_viewport(&self) -> bool {
        matches!(self, Self::Leaf { window: None })
    }

    /// Active window for a leaf or tab node.
    pub fn active_window(&self) -> Option<&UiId> {
        match self {
            Self::Leaf { window } => window.as_ref(),
            Self::Tabs { active, tabs } => tabs.get(*active).or_else(|| tabs.first()),
            Self::Split { .. } => None,
        }
    }

    fn contains_window(&self, window: &UiId) -> bool {
        match self {
            Self::Leaf { window: current } => current.as_ref() == Some(window),
            Self::Tabs { tabs, .. } => tabs.contains(window),
            Self::Split { first, second, .. } => {
                first.contains_window(window) || second.contains_window(window)
            }
        }
    }

    fn windows_into(&self, out: &mut Vec<UiId>) {
        match self {
            Self::Leaf {
                window: Some(window),
            } => out.push(window.clone()),
            Self::Tabs { tabs, .. } => out.extend(tabs.iter().cloned()),
            Self::Leaf { window: None } => {}
            Self::Split { first, second, .. } => {
                first.windows_into(out);
                second.windows_into(out);
            }
        }
    }

    fn has_viewport(&self) -> bool {
        match self {
            Self::Leaf { window: None } => true,
            Self::Split { first, second, .. } => first.has_viewport() || second.has_viewport(),
            Self::Leaf { .. } | Self::Tabs { .. } => false,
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
        }
    }

    fn prune_windows(self, keep: &HashSet<UiId>) -> Option<Self> {
        match self {
            Self::Leaf { window: None } => Some(Self::viewport()),
            Self::Leaf {
                window: Some(window),
            } => keep.contains(&window).then_some(Self::Leaf {
                window: Some(window),
            }),
            Self::Tabs { active, tabs } => {
                let active_window = tabs.get(active).cloned();
                let tabs: Vec<UiId> = tabs
                    .into_iter()
                    .filter(|window| keep.contains(window))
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
                Self::Leaf { window: None } => {
                    if side == UiDockSide::Center {
                        return Err("cannot tab into the viewport".to_string());
                    }
                    let viewport = Self::viewport();
                    let docked = Self::leaf(window);
                    *self = match side {
                        UiDockSide::Left | UiDockSide::Top => Self::split_with(
                            if side == UiDockSide::Left {
                                UiDockAxis::Horizontal
                            } else {
                                UiDockAxis::Vertical
                            },
                            0.24,
                            docked,
                            viewport,
                        ),
                        UiDockSide::Right | UiDockSide::Bottom => Self::split_with(
                            if side == UiDockSide::Right {
                                UiDockAxis::Horizontal
                            } else {
                                UiDockAxis::Vertical
                            },
                            0.76,
                            viewport,
                            docked,
                        ),
                        UiDockSide::Center => unreachable!(),
                    };
                    Ok(())
                }
                Self::Leaf {
                    window: Some(existing),
                } => {
                    let existing = existing.clone();
                    *self = Self::Tabs {
                        active: 1,
                        tabs: vec![existing, window],
                    };
                    Ok(())
                }
                Self::Tabs { tabs, active } => {
                    if !tabs.contains(&window) {
                        tabs.push(window);
                        *active = tabs.len() - 1;
                    } else if let Some(index) = tabs.iter().position(|tab| *tab == window) {
                        *active = index;
                    }
                    Ok(())
                }
                Self::Split { .. } => Err("dock path does not point at a leaf".to_string()),
            }
        }
    }

    fn remove_window(&mut self, window: &UiId) -> Option<Self> {
        match self {
            Self::Leaf { window: current } => {
                if current.as_ref() == Some(window) {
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
                let region = UiDockRegion {
                    path: path.clone(),
                    rect,
                    tabs: window.iter().cloned().collect(),
                    active: 0,
                    is_viewport: window.is_none(),
                };
                if window.is_none() {
                    out.viewport = Some(rect);
                    out.viewport_path = Some(path.clone());
                }
                out.leaves.push(region);
            }
            Self::Tabs { active, tabs } => {
                out.leaves.push(UiDockRegion {
                    path: path.clone(),
                    rect,
                    tabs: tabs.clone(),
                    active: (*active).min(tabs.len().saturating_sub(1)),
                    is_viewport: false,
                });
            }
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
const TAB_STRIP_HEIGHT: f32 = 30.0;

/// One laid-out dock leaf.
#[derive(Clone, Debug, PartialEq)]
pub struct UiDockRegion {
    pub path: Vec<usize>,
    pub rect: UiRect,
    pub tabs: Vec<UiId>,
    pub active: usize,
    pub is_viewport: bool,
}

impl UiDockRegion {
    pub fn active_window(&self) -> Option<&UiId> {
        self.tabs.get(self.active).or_else(|| self.tabs.first())
    }
}

/// A draggable divider between the two children of a split.
#[derive(Clone, Debug, PartialEq)]
pub struct UiDockSplitter {
    pub path: Vec<usize>,
    pub axis: UiDockAxis,
    pub rect: UiRect,
    pub ratio: f32,
    pub total: f32,
    pub min_ratio: f32,
    pub max_ratio: f32,
}

/// Result of laying out a dock tree in a host rectangle.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct UiDockRegions {
    pub leaves: Vec<UiDockRegion>,
    pub splitters: Vec<UiDockSplitter>,
    pub viewport: Option<UiRect>,
    pub viewport_path: Option<Vec<usize>>,
}

/// Serializable dock tree plus split minimums.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UiDockLayout {
    pub root: UiDockNode,
    /// Minimum logical size of a split child.
    pub minimum: f32,
}

impl Default for UiDockLayout {
    fn default() -> Self {
        Self {
            root: UiDockNode::default(),
            minimum: 140.0,
        }
    }
}

impl UiDockLayout {
    pub fn new(root: UiDockNode) -> Self {
        Self {
            root,
            ..Default::default()
        }
    }

    pub fn viewport() -> Self {
        Self::default()
    }

    pub fn from_ron(source: &str) -> Result<Self, String> {
        let layout: Self = ron::from_str(source).map_err(|error| error.to_string())?;
        layout.validate()?;
        Ok(layout)
    }

    pub fn to_ron(&self) -> Result<String, String> {
        ron::ser::to_string_pretty(self, ron::ser::PrettyConfig::default())
            .map_err(|error| error.to_string())
    }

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
        if self.root.is_viewport() && self.minimum <= 0.0 {
            return Err("dock minimum must be positive".to_string());
        }
        Ok(())
    }

    pub fn regions(&self, bounds: UiRect) -> UiDockRegions {
        let mut regions = UiDockRegions::default();
        let mut path = Vec::new();
        self.root
            .collect_regions(&mut path, bounds, self.minimum.max(1.0), &mut regions);
        regions
    }

    pub fn viewport_rect(&self, bounds: UiRect) -> Option<UiRect> {
        self.regions(bounds).viewport
    }

    pub fn is_default_viewport(&self) -> bool {
        self.root.is_viewport()
    }

    pub fn contains(&self, window: &UiId) -> bool {
        self.root.contains_window(window)
    }

    pub fn windows(&self) -> Vec<UiId> {
        let mut windows = Vec::new();
        self.root.windows_into(&mut windows);
        windows
    }

    /// Whether the layout still contains the scene viewport leaf.
    pub fn has_viewport(&self) -> bool {
        self.root.has_viewport()
    }

    /// Activates the tab containing `window` and returns whether it was found.
    pub fn focus_window(&mut self, window: &UiId) -> bool {
        self.root.focus_window(window)
    }

    /// Removes windows that are not in `keep` and collapses empty nodes.
    ///
    /// Viewport leaves are always kept. Returns `true` when the tree changed.
    pub fn prune_windows(&mut self, keep: &HashSet<UiId>) -> bool {
        let previous = self.root.clone();
        let root = std::mem::take(&mut self.root);
        self.root = root
            .prune_windows(keep)
            .unwrap_or_else(UiDockNode::viewport);
        if !self.root.has_viewport() {
            self.root = UiDockNode::viewport();
        }
        self.root != previous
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
            UiDockNode::Split { .. } => None,
        });
        let target_viewport = target.as_ref().is_some_and(UiDockNode::is_viewport);
        if anchor.as_ref() == Some(&window) {
            return Ok(());
        }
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
        self.root.dock_at(&path, window, side)
    }

    /// Adds a window to a leaf as a tab.
    pub fn add_tab(&mut self, path: &[usize], window: UiId) -> Result<(), String> {
        self.dock_window(window, path, UiDockSide::Center)
    }

    pub fn remove_window(&mut self, window: &UiId) -> bool {
        match self.root.remove_window(window) {
            Some(root) => {
                self.root = root;
                true
            }
            None => {
                self.root = UiDockNode::default();
                true
            }
        }
    }

    pub fn undock(&mut self, window: &UiId) -> bool {
        self.remove_window(window)
    }

    pub fn set_ratio(&mut self, path: &[usize], ratio: f32) -> bool {
        self.root.set_ratio(path, ratio)
    }

    pub fn set_active(&mut self, path: &[usize], active: usize) -> bool {
        self.root.set_active(path, active)
    }

    pub fn reorder_tab(&mut self, path: &[usize], from: usize, to: usize) -> bool {
        self.root.reorder_tab(path, from, to)
    }

    pub fn close_tab(&mut self, path: &[usize], index: usize) -> Option<UiId> {
        let window = self.root.take_tab(path, index)?;
        // A tab node that lost its last tab must collapse into its sibling.
        if self.root.is_empty_tabs_at(path) {
            self.remove_window(&window);
        }
        Some(window)
    }

    /// Splits the viewport on `side` and docks `window` there.
    pub fn dock_into_viewport(&mut self, window: UiId, side: UiDockSide) -> Result<(), String> {
        let regions = self.regions(UiRect::new(0.0, 0.0, 1000.0, 1000.0));
        let path = regions
            .viewport_path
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
            Self::Split { .. } => false,
        })
    }

    fn path_of_viewport(&self) -> Option<Vec<usize>> {
        self.path_to(UiDockNode::is_viewport)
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
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    /// False when the dock tree has no viewport leaf.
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
    pub fn full(width: f32, height: f32) -> Self {
        Self {
            x: 0.0,
            y: 0.0,
            width,
            height,
            valid: true,
        }
    }

    pub fn from_rect(rect: UiRect) -> Self {
        Self {
            x: rect.x,
            y: rect.y,
            width: rect.width,
            height: rect.height,
            valid: true,
        }
    }

    pub fn rect(self) -> Option<UiRect> {
        self.valid
            .then_some(UiRect::new(self.x, self.y, self.width, self.height))
    }

    pub fn is_full(self, width: f32, height: f32) -> bool {
        self.valid
            && self.x.abs() <= 0.5
            && self.y.abs() <= 0.5
            && (self.width - width).abs() <= 0.5
            && (self.height - height).abs() <= 0.5
    }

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
#[derive(Clone, Debug, Default)]
pub struct UiDockState {
    /// Enables docking and viewport publishing. Disabled by default so
    /// applications that only use floating windows keep the full-window scene
    /// fast path and do not get implicit drop targets.
    pub enabled: bool,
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
    pub viewport: UiViewportRect,
    pub regions: UiDockRegions,
    layout_dirty: bool,
    drag: Option<DockDrag>,
    tab_drag: Option<TabDrag>,
    strips: HashMap<String, Entity>,
}

impl UiDockState {
    pub fn new(layout: UiDockLayout) -> Self {
        Self {
            enabled: true,
            layout,
            ..Default::default()
        }
    }

    pub fn set_layout(&mut self, layout: UiDockLayout) {
        self.layout = layout;
        self.layout_dirty = true;
    }

    pub fn load_from_ron(&mut self, source: &str) -> Result<(), String> {
        self.layout = UiDockLayout::from_ron(source)?;
        self.layout_dirty = true;
        Ok(())
    }

    pub fn to_ron(&self) -> Result<String, String> {
        self.layout.to_ron()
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
        if let Ok(layout) = UiDockLayout::from_ron(&source) {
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
        let Ok(source) = self.layout.to_ron() else {
            return;
        };
        if let Ok(manager) = ignit_file_manager::FileManager::global()
            && manager.write_bytes(&path, source.as_bytes()).is_ok()
        {
            self.layout_dirty = false;
        }
    }

    pub fn dock(&mut self, window: UiId, path: &[usize], side: UiDockSide) {
        if self.layout.dock_window(window.clone(), path, side).is_ok() {
            self.layout_dirty = true;
        }
    }

    pub fn undock(&mut self, window: &UiId) {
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
            .filter(|leaf| !leaf.is_viewport && leaf.tabs.len() > 1)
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

    // Highlight the region a dragged window would dock into.
    let overlay_rect = world
        .get_resource::<UiDockState>()
        .and_then(|state| match &state.drag {
            Some(DockDrag::Window {
                current,
                moved: true,
                ..
            }) => Some(*current),
            _ => None,
        })
        .and_then(|point| drop_rect(&drop_target(&regions, bounds, point), &regions, bounds));
    update_drop_overlay(world, host, overlay_rect);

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
        if leaf.is_viewport {
            continue;
        }
        let has_tabs = leaf.tabs.len() > 1;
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
    if let Some((window, rect)) = dragged {
        if let Some(entity) = world
            .get_resource::<UiForest>()
            .and_then(|forest| forest.find(&window))
        {
            set_window_visible(world, entity, true);
        }
        apply_window_layout(world, &window, rect, None);
    }

    let docked: HashSet<UiId> = regions
        .leaves
        .iter()
        .flat_map(|leaf| leaf.tabs.iter().cloned())
        .collect();
    let tabbed: HashSet<UiId> = regions
        .leaves
        .iter()
        .filter(|leaf| leaf.tabs.len() > 1)
        .flat_map(|leaf| leaf.tabs.iter().cloned())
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
        if let Some(viewport) = regions.viewport {
            state.viewport = UiViewportRect::from_rect(viewport);
        } else {
            state.viewport = UiViewportRect::default();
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

/// Topmost floating or docked window under `point`.
///
/// Editors use this to keep canvas/scene input from acting through a window
/// that happens to overlap the viewport.
pub fn window_at(world: &World, point: UiPoint) -> Option<UiId> {
    top_floating_at(world, point).map(|(id, _)| id)
}

fn top_floating_at(world: &World, point: UiPoint) -> Option<(UiId, UiRect)> {
    let widgets = world.get_component_store::<UiWidget>()?;
    let computed = world.get_component_store::<crate::node::UiComputed>()?;
    let nodes = world.get_component_store::<UiNode>()?;
    let mut best: Option<(i32, UiId, UiRect)> = None;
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
        if best
            .as_ref()
            .is_none_or(|(raise, _, _)| widget.raise >= *raise)
        {
            best = Some((widget.raise, id, rect.rect));
        }
    }
    best.map(|(_, id, rect)| (id, rect))
}

/// Updates splitter drags, tab drags, tab closing, and dock drops.
///
/// Uses the regions computed by the previous [`apply`] call.
pub fn interact(world: &mut World, input: &UiInputState) {
    init(world);
    if !world
        .get_resource::<UiDockState>()
        .is_some_and(|state| state.enabled)
    {
        return;
    }
    if input.primary_pressed {
        start_interaction(world, input);
    }
    update_interaction(world, input);
    if input.primary_released {
        finish_interaction(world, input);
    }
}

fn start_interaction(world: &mut World, input: &UiInputState) {
    let point = input.pointer;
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

    // Tab strip interactions: ctrl-click closes, drag reorders.
    let tab_hit = world.get_resource::<UiDockState>().and_then(|state| {
        state.regions.leaves.iter().find_map(|leaf| {
            if leaf.tabs.len() < 2 || leaf.is_viewport {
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
    });
    if let Some((path, index, window)) = tab_hit {
        if input.modifiers.ctrl {
            if let Some(mut state) = world.get_resource_mut::<UiDockState>() {
                state.layout.close_tab(&path, index);
                state.layout_dirty = true;
            }
            return;
        }
        if let Some(mut state) = world.get_resource_mut::<UiDockState>() {
            state.tab_drag = Some(TabDrag {
                path,
                from: index,
                window,
                start: point,
                moved: false,
            });
        }
        return;
    }

    let floating = top_floating_at(world, point);
    if let Some((window, rect)) = floating
        && point.y <= rect.y + TAB_STRIP_HEIGHT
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
    if state.layout.close_tab(&tab.path, tab.from).is_some() {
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

    if let Some(tab_drag) = tab_drag
        && tab_drag.moved
    {
        let leaf = world.get_resource::<UiDockState>().and_then(|state| {
            state
                .regions
                .leaves
                .iter()
                .find(|leaf| leaf.path == tab_drag.path)
                .cloned()
        });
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
            // remove the tab and dock it at the release point.
            if let Some(mut state) = world.get_resource_mut::<UiDockState>()
                && state
                    .layout
                    .close_tab(&tab_drag.path, tab_drag.from)
                    .is_some()
            {
                state.layout_dirty = true;
            }
            let (bounds, regions) = {
                let Some(state) = world.get_resource::<UiDockState>() else {
                    return;
                };
                (
                    dock_bounds(world, &state).unwrap_or_default(),
                    state.regions.clone(),
                )
            };
            apply_drop(
                world,
                &tab_drag.window,
                drop_target(&regions, bounds, input.pointer),
                bounds,
            );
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
    let (bounds, regions) = {
        let Some(state) = world.get_resource::<UiDockState>() else {
            return;
        };
        (
            dock_bounds(world, &state).unwrap_or_default(),
            state.regions.clone(),
        )
    };
    apply_drop(
        world,
        &window,
        drop_target(&regions, bounds, input.pointer),
        bounds,
    );
}

fn apply_drop(world: &mut World, window: &UiId, target: DropTarget, bounds: UiRect) {
    match target {
        DropTarget::Viewport(side) => {
            if let Some(mut state) = world.get_resource_mut::<UiDockState>() {
                if let Err(error) = state.layout.dock_into_viewport(window.clone(), side) {
                    log::warn!("Docking '{window}' failed: {error}");
                } else {
                    state.layout_dirty = true;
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
        DropTarget::Leaf(path) => {
            if let Some(mut state) = world.get_resource_mut::<UiDockState>()
                && state.layout.add_tab(&path, window.clone()).is_ok()
            {
                state.layout_dirty = true;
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
}

fn drop_target(regions: &UiDockRegions, bounds: UiRect, point: UiPoint) -> DropTarget {
    if !bounds.contains(point) {
        return DropTarget::Float;
    }
    // Dropping on an existing panel tabs into it, even near the outer edge.
    if let Some(leaf) = regions
        .leaves
        .iter()
        .find(|leaf| !leaf.is_viewport && leaf.rect.contains(point))
    {
        return DropTarget::Leaf(leaf.path.clone());
    }
    if let Some(viewport) = regions.viewport
        && viewport.contains(point)
    {
        // A thin band at the host edge expands to the full height/width;
        // further in splits only the viewport.
        let outer = 24.0;
        if point.x <= bounds.x + outer {
            return DropTarget::Root(UiDockSide::Left);
        }
        if point.x >= bounds.x + bounds.width - outer {
            return DropTarget::Root(UiDockSide::Right);
        }
        if point.y <= bounds.y + outer {
            return DropTarget::Root(UiDockSide::Top);
        }
        if point.y >= bounds.y + bounds.height - outer {
            return DropTarget::Root(UiDockSide::Bottom);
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
        return side.map_or(DropTarget::Float, DropTarget::Viewport);
    }
    DropTarget::Float
}

fn drop_rect(target: &DropTarget, regions: &UiDockRegions, bounds: UiRect) -> Option<UiRect> {
    match target {
        DropTarget::Float => None,
        DropTarget::Leaf(path) => regions
            .leaves
            .iter()
            .find(|leaf| &leaf.path == path)
            .map(|leaf| leaf.rect),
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

fn update_drop_overlay(world: &mut World, host: Entity, rect: Option<UiRect>) {
    let id: UiId = "__dock_drop_overlay".into();
    let existing = world
        .get_resource::<UiForest>()
        .and_then(|forest| forest.find(&id));
    if existing.is_none() && rect.is_none() {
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
        world
            .attach_component(&entity, UiInteraction::default())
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

    let Some(rect) = rect else {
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
            left: UiDimension::Length(rect.x),
            right: UiDimension::Auto,
            top: UiDimension::Length(rect.y),
            bottom: UiDimension::Auto,
        })
        .size(rect.width, rect.height);
    let mut style = UiStyle::default()
        .radius(4.0)
        .visible(true)
        .background(UiColor::rgba([0.25, 0.5, 0.9, 0.16]));
    style.border = Some(crate::style::UiBorder {
        width: 2.0,
        color: UiColor::token("accent"),
    });
    let _ = world.attach_component(&entity, layout);
    let _ = world.attach_component(&entity, style);
    mark_dirty(world, entity, UiDirty::LAYOUT | UiDirty::PAINT);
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
    let max_y = (bounds.y + bounds.height - 32.0).max(bounds.y);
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

    #[test]
    fn root_edge_expands_while_viewport_edge_sandwiches() {
        let layout = UiDockLayout::default();
        let regions = layout.regions(bounds());
        let viewport = regions.viewport.unwrap();
        let y = viewport.y + viewport.height * 0.5;
        assert_eq!(
            drop_target(
                &regions,
                bounds(),
                UiPoint::new(bounds().x + bounds().width - 4.0, y)
            ),
            DropTarget::Root(UiDockSide::Right)
        );
        assert_eq!(
            drop_target(
                &regions,
                bounds(),
                UiPoint::new(bounds().x + bounds().width - 40.0, y)
            ),
            DropTarget::Viewport(UiDockSide::Right)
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
            drop_target(&regions, bounds(), centre(left.rect)),
            DropTarget::Leaf(left.path.clone())
        );
        assert_eq!(
            drop_target(&regions, bounds(), centre(right.rect)),
            DropTarget::Leaf(right.path.clone())
        );
        assert_eq!(
            drop_target(&regions, bounds(), centre(bottom.rect)),
            DropTarget::Leaf(bottom.path.clone())
        );

        let viewport = regions.viewport.unwrap();
        assert_eq!(
            drop_target(
                &regions,
                bounds(),
                UiPoint::new(
                    viewport.x + viewport.width * 0.5,
                    viewport.y + viewport.height - 4.0
                )
            ),
            DropTarget::Viewport(UiDockSide::Bottom)
        );
        assert_eq!(
            drop_target(
                &regions,
                bounds(),
                UiPoint::new(
                    viewport.x + viewport.width - 4.0,
                    viewport.y + viewport.height * 0.5
                )
            ),
            DropTarget::Viewport(UiDockSide::Right)
        );
        assert_eq!(
            drop_target(&regions, bounds(), UiPoint::new(5000.0, 5000.0)),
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

        let mut state = UiDockState::default();
        state.enabled = true;
        state.host = Some("dock_host".into());
        state.top_inset = 0.0;
        state.layout = UiDockLayout::new(UiDockNode::split_with(
            UiDockAxis::Horizontal,
            0.25,
            UiDockNode::tabs(["outliner", "themes"]),
            UiDockNode::viewport(),
        ));
        world.insert_resource(state);
        apply(&mut world);
        assert_eq!(
            strip_tabs(&world),
            vec![vec!["outliner".to_string(), "themes".to_string()]]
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
        world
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
            .collect()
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
    fn pruning_every_window_leaves_a_viewport() {
        let mut layout = UiDockLayout::new(UiDockNode::tabs(["a", "b"]));
        assert!(layout.prune_windows(&HashSet::new()));
        assert!(layout.is_default_viewport());
        assert!(layout.has_viewport());
    }

    #[test]
    fn default_layout_is_a_full_viewport() {
        let layout = UiDockLayout::default();
        let regions = layout.regions(bounds());
        assert_eq!(regions.viewport, Some(bounds()));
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
        let mut state = UiDockState::default();
        state.enabled = true;
        state.regions.splitters.push(UiDockSplitter {
            path: Vec::new(),
            axis: UiDockAxis::Horizontal,
            rect: UiRect::new(97.0, 0.0, 6.0, 600.0),
            ratio: 0.5,
            total: 600.0,
            min_ratio: 0.1,
            max_ratio: 0.9,
        });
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
    fn tab_press_and_release_do_not_deadlock() {
        let mut world = World::new();
        let mut state = UiDockState::default();
        state.enabled = true;
        state.regions.leaves.push(UiDockRegion {
            path: Vec::new(),
            rect: UiRect::new(0.0, 0.0, 400.0, 300.0),
            tabs: vec!["first".into(), "second".into()],
            active: 0,
            is_viewport: false,
        });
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
}
