//! Panel registry for editor shells and plugins.

use serde::{Deserialize, Serialize};

pub type PanelId = String;

/// Where a panel is docked by default. The shell only records intent; the
/// editor application turns these regions into a dock layout.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum PanelRegion {
    #[default]
    Left,
    Right,
    Bottom,
    Center,
    Floating,
}

impl PanelRegion {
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
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PanelDescriptor {
    pub id: PanelId,
    pub title: String,
    pub region: PanelRegion,
    pub order: i32,
    pub visible: bool,
    /// Optional plugin/document kind this panel belongs to. `None` is global.
    pub owner: Option<String>,
}

impl PanelDescriptor {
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

    pub fn order(mut self, order: i32) -> Self {
        self.order = order;
        self
    }

    pub fn owner(mut self, owner: impl Into<String>) -> Self {
        self.owner = Some(owner.into());
        self
    }

    pub fn visible(mut self, visible: bool) -> Self {
        self.visible = visible;
        self
    }
}

/// Ordered collection of panel descriptors.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PanelRegistry {
    panels: Vec<PanelDescriptor>,
}

impl PanelRegistry {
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

    pub fn remove(&mut self, id: &str) -> Option<PanelDescriptor> {
        let index = self.panels.iter().position(|panel| panel.id == id)?;
        Some(self.panels.remove(index))
    }

    pub fn get(&self, id: &str) -> Option<&PanelDescriptor> {
        self.panels.iter().find(|panel| panel.id == id)
    }

    pub fn get_mut(&mut self, id: &str) -> Option<&mut PanelDescriptor> {
        self.panels.iter_mut().find(|panel| panel.id == id)
    }

    pub fn contains(&self, id: &str) -> bool {
        self.get(id).is_some()
    }

    pub fn panels(&self) -> &[PanelDescriptor] {
        &self.panels
    }

    pub fn panels_in(&self, region: PanelRegion) -> impl Iterator<Item = &PanelDescriptor> {
        self.panels
            .iter()
            .filter(move |panel| panel.region == region)
    }

    pub fn visible(&self) -> impl Iterator<Item = &PanelDescriptor> {
        self.panels.iter().filter(|panel| panel.visible)
    }

    pub fn toggle(&mut self, id: &str) -> bool {
        let Some(panel) = self.get_mut(id) else {
            return false;
        };
        panel.visible = !panel.visible;
        panel.visible
    }

    pub fn len(&self) -> usize {
        self.panels.len()
    }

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
