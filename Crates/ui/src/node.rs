//! ECS components for retained UI nodes.

use bitflags::bitflags;
use ignit_ecs::Entity;
use serde::{Deserialize, Serialize};

use crate::geometry::{UiPoint, UiRect, UiSize};
use crate::id::UiId;
use crate::style::UiStyle;

/// Hierarchy data for one UI node.
#[derive(Clone, Debug)]
pub struct UiNode {
    /// Stable identifier of the node.
    pub id: UiId,
    /// Parent entity, or `None` for roots.
    pub parent: Option<Entity>,
    /// Child entities in tree order.
    pub children: Vec<Entity>,
}

impl UiNode {
    /// Creates a node component with the given stable ID and no relations.
    pub fn new(id: impl Into<UiId>) -> Self {
        Self {
            id: id.into(),
            parent: None,
            children: Vec::new(),
        }
    }
}

/// Root viewport and ordering for a UI tree.
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct UiView {
    /// Logical viewport size.
    pub size: UiSize,
    #[serde(default)]
    /// Logical viewport offset.
    pub offset: UiPoint,
    /// Logical-to-physical scale factor.
    pub scale: f32,
    /// Root paint/sort order.
    pub order: i32,
    /// Whether the root is visible.
    pub visible: bool,
    /// Whether the root is modal.
    pub modal: bool,
}

impl Default for UiView {
    fn default() -> Self {
        Self {
            size: UiSize::new(800.0, 600.0),
            offset: UiPoint::ZERO,
            scale: 1.0,
            order: 0,
            visible: true,
            modal: false,
        }
    }
}

impl UiView {
    /// Creates a view with the given logical size and default settings.
    pub fn new(width: f32, height: f32) -> Self {
        Self {
            size: UiSize::new(width, height),
            ..Default::default()
        }
    }

    /// Fits a root view of `reference_size` inside `viewport`, preserving
    /// aspect ratio and centering it.
    pub fn fit_in(viewport: UiRect, reference_size: UiSize, order: i32) -> Self {
        let width = reference_size.width.max(1.0);
        let height = reference_size.height.max(1.0);
        let available_width = viewport.width.max(1.0);
        let available_height = viewport.height.max(1.0);
        let scale = (available_width / width)
            .min(available_height / height)
            .max(0.001);
        let offset = UiPoint::new(
            (viewport.x + (available_width - width * scale) * 0.5) / scale,
            (viewport.y + (available_height - height * scale) * 0.5) / scale,
        );
        Self {
            size: UiSize::new(width, height),
            offset,
            scale,
            order,
            visible: true,
            modal: false,
        }
    }
}

/// Theme selection and inherited classes for a subtree.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct UiThemeScope {
    /// Named theme selected for this subtree.
    pub theme: Option<String>,
    /// Style classes inherited by this subtree.
    pub classes: Vec<String>,
}

impl UiThemeScope {
    /// Creates a theme scope selecting `theme`.
    pub fn theme(theme: impl Into<String>) -> Self {
        Self {
            theme: Some(theme.into()),
            classes: Vec::new(),
        }
    }

    /// Appends an inherited style class.
    pub fn class(mut self, class: impl Into<String>) -> Self {
        self.classes.push(class.into());
        self
    }
}

/// Runtime interaction state.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
pub struct UiInteraction {
    /// Whether the pointer is over the node.
    pub hovered: bool,
    /// Whether the node is currently pressed.
    pub pressed: bool,
    /// Whether the node has keyboard focus.
    pub focused: bool,
    /// Whether the node is disabled.
    pub disabled: bool,
    /// Whether the pointer is inside the node.
    pub pointer_inside: bool,
    /// Whether the node captured the pointer during a drag.
    pub captured: bool,
}

impl UiInteraction {
    /// Maps interaction flags to the highest-priority visual style state.
    pub fn state(&self) -> crate::style::UiState {
        if self.disabled {
            crate::style::UiState::Disabled
        } else if self.pressed {
            crate::style::UiState::Pressed
        } else if self.hovered {
            crate::style::UiState::Hovered
        } else if self.focused {
            crate::style::UiState::Focused
        } else {
            crate::style::UiState::Normal
        }
    }
}

/// Keyboard focus order and ring behavior.
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct UiFocusable {
    /// Tab order index; lower values focus first.
    pub tab_index: i32,
    /// Whether keyboard focus draws a focus ring.
    pub focus_ring: bool,
    /// Whether the node is disabled for focus.
    pub disabled: bool,
}

impl Default for UiFocusable {
    fn default() -> Self {
        Self {
            tab_index: 0,
            focus_ring: true,
            disabled: false,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
/// Semantic action category.
pub enum UiActionKind {
    #[default]
    /// Default click action.
    Click,
    /// Submit action for text fields.
    Submit,
    /// Value changed action for inputs.
    ValueChanged,
    /// Custom action.
    Custom,
}

/// Semantic action emitted when a widget is activated.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UiAction {
    /// Action kind.
    pub kind: UiActionKind,
    /// Action name emitted to game systems.
    pub name: String,
    /// Optional action payload.
    pub payload: Option<String>,
}

impl UiAction {
    /// Creates a click action with the given name.
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            kind: UiActionKind::Click,
            name: name.into(),
            payload: None,
        }
    }

    /// Sets the action kind.
    pub fn kind(mut self, kind: UiActionKind) -> Self {
        self.kind = kind;
        self
    }

    /// Sets an optional action payload.
    pub fn payload(mut self, payload: impl Into<String>) -> Self {
        self.payload = Some(payload.into());
        self
    }
}

bitflags! {
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    /// Dirty-state bit flags for retained UI nodes.
    pub struct UiDirty: u8 {
        /// Geometry layout must be recomputed.
        const LAYOUT = 0b0000_0001;
        /// Paint output must be rebuilt.
        const PAINT = 0b0000_0010;
        /// Text shaping or content changed.
        const TEXT = 0b0000_0100;
        /// Parent/child hierarchy changed.
        const HIERARCHY = 0b0000_1000;
        /// Focus state changed.
        const FOCUS = 0b0001_0000;
        /// Every dirty flag.
        const ALL = Self::LAYOUT.bits()
            | Self::PAINT.bits()
            | Self::TEXT.bits()
            | Self::HIERARCHY.bits()
            | Self::FOCUS.bits();
    }
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
/// Scroll position and content/viewport measurements for a scroll container.
pub struct UiScroll {
    /// Current scroll offset.
    pub offset: UiPoint,
    /// Full content size.
    pub content_size: UiSize,
    /// Visible viewport size.
    pub viewport_size: UiSize,
}

impl UiScroll {
    /// Maximum valid scroll offset.
    pub fn max_offset(&self) -> UiPoint {
        UiPoint::new(
            (self.content_size.width - self.viewport_size.width).max(0.0),
            (self.content_size.height - self.viewport_size.height).max(0.0),
        )
    }

    /// Clamps the scroll offset to the valid range.
    pub fn clamp(&mut self) {
        let max = self.max_offset();
        self.offset.x = self.offset.x.clamp(0.0, max.x);
        self.offset.y = self.offset.y.clamp(0.0, max.y);
    }
}

/// Output of the layout pass.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
pub struct UiComputed {
    /// Computed layout rectangle.
    pub rect: UiRect,
    /// Content rectangle inside padding.
    pub content: UiRect,
    /// Effective clip rectangle, if clipped.
    pub clip: Option<UiRect>,
    /// Paint and hit-test z order.
    pub z_index: i32,
    /// Whether the node is visible.
    pub visible: bool,
}

impl UiComputed {
    /// Whether `point` hits this node, respecting visibility and clipping.
    pub fn is_hit(&self, point: UiPoint) -> bool {
        self.visible
            && self.rect.contains(point)
            && self.clip.is_none_or(|clip| clip.contains(point))
    }
}

/// Marker component for a UI root entity.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
pub struct UiRoot;

/// Explicit paint order for a node and its subtree.
///
/// The layout pass normally derives [`UiComputed::z_index`] from the tree order
/// and the widget kind. A node that carries this component uses its value as
/// its z index instead, so transient overlays such as the dock drop highlight
/// or editor preview popups paint above floating windows without changing the
/// tree or the input order.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
pub struct UiPaintOrder(
    /// Explicit paint order value used as the node's z index.
    pub i32,
);

/// Marker component for a scroll container.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
pub struct UiScrollContainer;

/// Inline style component, resolved by the style pass into
/// [`UiResolvedStyle`](crate::style::UiResolvedStyle).
pub type UiStyleComponent = UiStyle;
