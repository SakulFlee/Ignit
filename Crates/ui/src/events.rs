//! UI events emitted to game systems.

use ignit_ecs::Entity;

use crate::geometry::UiPoint;
use crate::id::UiId;
use crate::node::UiAction;

#[derive(Clone, Debug)]
/// UI interaction and value-change event emitted to game systems.
pub enum UiEvent {
    /// Pointer entered the node.
    Hover {
        /// Node entity that was hovered.
        entity: Entity,
        /// Stable ID of the node.
        id: UiId,
    },
    /// Primary click completed on the node.
    Click {
        /// Node entity that was clicked.
        entity: Entity,
        /// Stable ID of the node.
        id: UiId,
    },
    /// Primary button pressed on the node.
    Press {
        /// Node entity that was pressed.
        entity: Entity,
        /// Stable ID of the node.
        id: UiId,
    },
    /// Primary button released over the node.
    Release {
        /// Node entity that was released.
        entity: Entity,
        /// Stable ID of the node.
        id: UiId,
    },
    /// Node gained keyboard focus.
    Focus {
        /// Focused entity.
        entity: Entity,
        /// Stable ID of the focused node.
        id: UiId,
    },
    /// Node lost keyboard focus.
    Blur {
        /// Entity that lost focus.
        entity: Entity,
        /// Stable ID of the node.
        id: UiId,
    },
    /// Editable field submitted its value.
    Submit {
        /// Entity that submitted.
        entity: Entity,
        /// Stable ID of the submitted node.
        id: UiId,
        /// Submitted text value.
        value: String,
    },
    /// Widget value changed.
    ValueChanged {
        /// Entity whose value changed.
        entity: Entity,
        /// Stable ID of the widget.
        id: UiId,
        /// New value as text.
        value: String,
    },
    /// Pointer drag delta.
    Drag {
        /// Entity being dragged.
        entity: Entity,
        /// Stable ID of the dragged node.
        id: UiId,
        /// Pointer movement delta in logical pixels.
        delta: UiPoint,
    },
    /// Scroll delta.
    Scroll {
        /// Scrolled entity.
        entity: Entity,
        /// Stable ID of the scrolled node.
        id: UiId,
        /// Wheel scroll delta in logical pixels.
        delta: UiPoint,
    },
    /// Semantic action emitted by a widget.
    Action {
        /// Entity carrying the action.
        entity: Entity,
        /// Stable ID of the action node.
        id: UiId,
        /// Action payload.
        action: UiAction,
    },
}

impl UiEvent {
    /// Returns the entity associated with any event variant.
    pub fn entity(&self) -> Entity {
        match self {
            Self::Hover { entity, .. }
            | Self::Click { entity, .. }
            | Self::Press { entity, .. }
            | Self::Release { entity, .. }
            | Self::Focus { entity, .. }
            | Self::Blur { entity, .. }
            | Self::Submit { entity, .. }
            | Self::ValueChanged { entity, .. }
            | Self::Drag { entity, .. }
            | Self::Scroll { entity, .. }
            | Self::Action { entity, .. } => *entity,
        }
    }

    /// Returns the stable ID associated with any event variant.
    pub fn id(&self) -> &UiId {
        match self {
            Self::Hover { id, .. }
            | Self::Click { id, .. }
            | Self::Press { id, .. }
            | Self::Release { id, .. }
            | Self::Focus { id, .. }
            | Self::Blur { id, .. }
            | Self::Submit { id, .. }
            | Self::ValueChanged { id, .. }
            | Self::Drag { id, .. }
            | Self::Scroll { id, .. }
            | Self::Action { id, .. } => id,
        }
    }
}
