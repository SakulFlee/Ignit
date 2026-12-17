//! Panel registry for editor shells and plugins.

use serde::{Deserialize, Serialize};

/// Stable identifier of a registered editable panel.
pub type PanelId = String;

/// Where a panel is docked by default. The shell only records intent; the
/// editor application turns these regions into a dock layout.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum PanelRegion {
    /// Left-hand dock column.
    #[default]
    Left,
    /// Right-hand dock column.
    Right,
    /// Bottom dock row.
    Bottom,
    /// Central work area.
    Center,
    /// Free-floating window outside the dock layout.
    Floating,
}

impl PanelRegion {
    /// Returns the human-readable region name.
    pub fn label(self) -> &'static str {
        match self {
            Self::Left => "Left",
            Self::Right => "Right",
            Self::Bottom => "Bottom",
            Self::Center => "Center",
            Self::Floating => "Floating",
        }
    }
}

/// Describes a panel. Rendering is implemented by the editor application.
///
/// Descriptors carry only metadata: identity, title, default region, ordering,
/// visibility, and an optional owning plugin or document kind.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PanelDescriptor {
    /// Unique panel identifier.
    pub id: PanelId,
    /// Human-readable panel title.
    pub title: String,
    /// Default dock region for the panel.
    pub region: PanelRegion,
    /// Sort order within a region; lower values appear first.
    pub order: i32,
    /// Whether the panel is currently visible.
    pub visible: bool,
    /// Optional plugin/document kind this panel belongs to. `None` is global.
    pub owner: Option<String>,
}

impl PanelDescriptor {
    /// Creates a visible, globally owned panel with order `0`.
    pub fn new(id: impl Into<PanelId>, title: impl Into<String>, region: PanelRegion) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            region,
            order: 0,
            visible: true,
            owner: None,
        }
    }

    /// Sets the panel's sort order, returning the updated descriptor.
    pub fn order(mut self, order: i32) -> Self {
        self.order = order;
        self
    }

    /// Sets the panel's owning plugin or document kind, returning the updated
    /// descriptor.
    pub fn owner(mut self, owner: impl Into<String>) -> Self {
        self.owner = Some(owner.into());
        self
    }

    /// Sets the panel's visibility, returning the updated descriptor.
    pub fn visible(mut self, visible: bool) -> Self {
        self.visible = visible;
        self
    }
}

/// Ordered collection of panel descriptors.
///
/// Registration is keyed by panel ID; registering an ID that already exists
/// replaces the stored descriptor. The collection stays sorted by `order` and
/// then by `title`.
///
/// # Example
///
/// ```
/// use ignit_editor::{PanelDescriptor, PanelRegion, PanelRegistry};
///
/// let mut registry = PanelRegistry::new();
/// registry.register(PanelDescriptor::new(
///     "outliner",
///     "Outliner",
///     PanelRegion::Left,
/// ));
/// registry.register(
///     PanelDescriptor::new("inspector", "Inspector", PanelRegion::Right).order(10),
/// );
/// assert_eq!(registry.len(), 2);
/// assert!(registry.contains("outliner"));
/// assert!(!registry.toggle("outliner"));
/// assert_eq!(registry.visible().count(), 1);
/// ```
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PanelRegistry {
    panels: Vec<PanelDescriptor>,
}

impl PanelRegistry {
    /// Creates an empty panel registry.
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers or replaces a panel by ID and keeps the list sorted.
    pub fn register(&mut self, panel: PanelDescriptor) {
        if let Some(existing) = self.panels.iter_mut().find(|entry| entry.id == panel.id) {
            *existing = panel;
        } else {
            self.panels.push(panel);
        }
        self.panels
            .sort_by(|a, b| a.order.cmp(&b.order).then_with(|| a.title.cmp(&b.title)));
    }

    /// Removes and returns the panel with the given ID, if registered.
    pub fn remove(&mut self, id: &str) -> Option<PanelDescriptor> {
        let index = self.panels.iter().position(|panel| panel.id == id)?;
        Some(self.panels.remove(index))
    }

    /// Returns the descriptor with the given ID, if registered.
    pub fn get(&self, id: &str) -> Option<&PanelDescriptor> {
        self.panels.iter().find(|panel| panel.id == id)
    }

    /// Returns a mutable descriptor for the given ID, if registered.
    pub fn get_mut(&mut self, id: &str) -> Option<&mut PanelDescriptor> {
        self.panels.iter_mut().find(|panel| panel.id == id)
    }

    /// Returns `true` when a panel with the given ID is registered.
    pub fn contains(&self, id: &str) -> bool {
        self.get(id).is_some()
    }

    /// Returns all registered panels in sorted order.
    pub fn panels(&self) -> &[PanelDescriptor] {
        &self.panels
    }

    /// Iterates over registered panels assigned to `region`.
    pub fn panels_in(&self, region: PanelRegion) -> impl Iterator<Item = &PanelDescriptor> {
        self.panels
            .iter()
            .filter(move |panel| panel.region == region)
    }

    /// Iterates over panels whose `visible` flag is set.
    pub fn visible(&self) -> impl Iterator<Item = &PanelDescriptor> {
        self.panels.iter().filter(|panel| panel.visible)
    }

    /// Toggles a panel's visibility and returns its new visibility state.
    ///
    /// Returns `false` when no panel with the given ID is registered.
    pub fn toggle(&mut self, id: &str) -> bool {
        let Some(panel) = self.get_mut(id) else {
            return false;
        };
        panel.visible = !panel.visible;
        panel.visible
    }

    /// Returns the number of registered panels.
    pub fn len(&self) -> usize {
        self.panels.len()
    }

    /// Returns `true` when no panels are registered.
    pub fn is_empty(&self) -> bool {
        self.panels.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registration_replaces_and_sorts_panels() {
        let mut registry = PanelRegistry::new();
        registry.register(PanelDescriptor::new("b", "Bravo", PanelRegion::Right).order(20));
        registry.register(PanelDescriptor::new("a", "Alpha", PanelRegion::Left).order(10));
        registry.register(PanelDescriptor::new("a", "Alpha 2", PanelRegion::Left).order(5));

        let ids: Vec<&str> = registry.panels().iter().map(|p| p.id.as_str()).collect();
        assert_eq!(ids, vec!["a", "b"]);
        assert_eq!(registry.get("a").unwrap().title, "Alpha 2");
        assert_eq!(registry.panels_in(PanelRegion::Left).count(), 1);
    }

    #[test]
    fn toggling_a_panel_changes_visibility() {
        let mut registry = PanelRegistry::new();
        registry.register(PanelDescriptor::new(
            "outliner",
            "Outliner",
            PanelRegion::Left,
        ));
        assert!(!registry.toggle("outliner"));
        assert!(!registry.get("outliner").unwrap().visible);
        assert_eq!(registry.visible().count(), 0);
        assert!(registry.toggle("outliner"));
    }
}
