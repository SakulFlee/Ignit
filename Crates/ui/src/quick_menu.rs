//! Reusable searchable quick-settings menu model.
//!
//! Modules register [`QuickSetting`] entries in [`QuickMenuRegistry`]; the UI
//! renderer builds the searchable modal from those entries and applies changes
//! through [`QuickSetting::apply`]. The current query/selection lives in
//! [`QuickMenuState`].
//!
//! ```
//! use ignit_ecs::World;
//! use ignit_ui::{
//!     QuickMenuRegistry, QuickSetting, QuickSettingChange, QuickSettingValue,
//! };
//!
//! struct MySetting;
//!
//! impl QuickSetting for MySetting {
//!     fn id(&self) -> &'static str { "game.my_setting" }
//!     fn section(&self) -> &'static str { "Game" }
//!     fn label(&self) -> &'static str { "My setting" }
//!     fn tags(&self) -> &'static [&'static str] { &["example"] }
//!     fn value(&self, _world: &World) -> Option<QuickSettingValue> {
//!         Some(QuickSettingValue::Toggle(false))
//!     }
//!     fn apply(&self, _world: &mut World, _change: QuickSettingChange) {}
//! }
//!
//! let mut world = World::new();
//! ignit_ui::init(&mut world);
//! world
//!     .get_resource_mut::<QuickMenuRegistry>()
//!     .expect("quick menu registry")
//!     .register(Box::new(MySetting));
//! ```

use std::sync::Arc;

use ignit_ecs::World;

/// Current value of a quick setting.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum QuickSettingValue {
    /// A boolean toggle.
    Toggle(bool),
    /// One selected option from a cyclic/radio-style setting.
    Choice {
        /// Index into the option labels.
        selected: usize,
        /// Option labels in cycle order.
        labels: &'static [&'static str],
    },
}

/// User action applied to a quick setting.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QuickSettingChange {
    /// Activate the row: toggle a boolean or advance a choice forward.
    Activate,
    /// Move a choice forward/backward by a delta.
    Step(i32),
    /// Select an exact choice index.
    Set(usize),
}

/// One searchable quick setting contributed by an engine module or game.
pub trait QuickSetting: Send + Sync {
    /// Stable identifier, unique across the registry.
    fn id(&self) -> &'static str;
    /// Section header used to group rows in the menu.
    fn section(&self) -> &'static str;
    /// User-facing row label.
    fn label(&self) -> &'static str;
    /// Additional search tags/tags.
    fn tags(&self) -> &'static [&'static str] {
        &[]
    }
    /// Returns the current value, or `None` when the setting is unavailable.
    fn value(&self, world: &World) -> Option<QuickSettingValue>;
    /// Applies a change to the underlying ECS state.
    fn apply(&self, world: &mut World, change: QuickSettingChange);
}

/// Registry of quick settings.
#[derive(Default)]
pub struct QuickMenuRegistry {
    settings: Vec<Arc<dyn QuickSetting>>,
}

impl QuickMenuRegistry {
    /// Registers a setting. Replaces an existing entry with the same id.
    pub fn register(&mut self, setting: Box<dyn QuickSetting>) {
        let setting: Arc<dyn QuickSetting> = Arc::from(setting);
        let id = setting.id();
        if let Some(index) = self.settings.iter().position(|entry| entry.id() == id) {
            self.settings[index] = setting;
        } else {
            self.settings.push(setting);
        }
    }

    /// Registered settings in display order.
    pub fn settings(&self) -> &[Arc<dyn QuickSetting>] {
        &self.settings
    }

    /// Returns a cloned handle to a registered setting.
    pub fn setting(&self, index: usize) -> Option<Arc<dyn QuickSetting>> {
        self.settings.get(index).cloned()
    }
}

/// Persistent quick-menu state.
#[derive(Clone, Debug, Default)]
pub struct QuickMenuState {
    /// Whether the modal is open.
    pub open: bool,
    /// Current search query.
    pub query: String,
    /// Selected index into the filtered row list.
    pub selected: usize,
}

impl QuickMenuState {
    /// Clears the query and selection when opening.
    pub fn open(&mut self) {
        self.open = true;
        self.query.clear();
        self.selected = 0;
    }

    /// Closes the menu.
    pub fn close(&mut self) {
        self.open = false;
        self.query.clear();
        self.selected = 0;
    }
}

/// Returns a match score for `query` against `haystack`, or `None`.
///
/// Empty queries match everything. Each whitespace token must match as a
/// case-insensitive subsequence; contiguous and word-boundary matches score
/// higher so prefix/word searches rank first.
pub fn fuzzy_match(query: &str, haystack: &str) -> Option<i32> {
    let query = query.trim();
    if query.is_empty() {
        return Some(0);
    }
    let haystack = haystack.to_ascii_lowercase();
    let mut total = 0;
    for token in query.split_whitespace() {
        let token = token.to_ascii_lowercase();
        total += fuzzy_token(&token, &haystack)?;
    }
    Some(total)
}

fn fuzzy_token(token: &str, haystack: &str) -> Option<i32> {
    if let Some(index) = haystack.find(token) {
        let boundary = index == 0
            || haystack
                .as_bytes()
                .get(index.wrapping_sub(1))
                .is_some_and(|byte| !byte.is_ascii_alphanumeric());
        return Some(1000 - index as i32 + if boundary { 200 } else { 0 });
    }
    let mut haystack_chars = haystack.char_indices();
    let mut last_index: Option<usize> = None;
    let mut score = 0;
    for ch in token.chars() {
        let mut found = None;
        for (index, candidate) in haystack_chars.by_ref() {
            if candidate == ch {
                found = Some(index);
                break;
            }
        }
        let index = found?;
        if let Some(last) = last_index {
            if index == last + 1 {
                score += 25;
            } else {
                score -= (index - last).min(20) as i32;
            }
        } else {
            score += 100 - index.min(80) as i32;
        }
        last_index = Some(index);
    }
    Some(score.max(1))
}

/// Returns registry indices of settings visible for `query` in display order.
pub fn filtered_indices(registry: &QuickMenuRegistry, world: &World, query: &str) -> Vec<usize> {
    let mut matched = Vec::new();
    for (index, setting) in registry.settings().iter().enumerate() {
        if setting.value(world).is_none() {
            continue;
        }
        let mut haystack = String::new();
        haystack.push_str(setting.section());
        haystack.push(' ');
        haystack.push_str(setting.label());
        for keyword in setting.tags() {
            haystack.push(' ');
            haystack.push_str(keyword);
        }
        if fuzzy_match(query, &haystack).is_some() {
            matched.push(index);
        }
    }
    matched
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fuzzy_matching_handles_words_and_subsequences() {
        assert!(
            fuzzy_match(
                "sphere bounds",
                "Debug render overlay Model bounds Off Spheres Boxes Both"
            )
            .is_some()
        );
        assert!(fuzzy_match("wireframe", "Model wireframe").is_some());
        assert!(fuzzy_match("spr", "Sphere").is_some());
        assert!(fuzzy_match("audio zones", "Audio debug overlay Zones").is_some());
        assert!(fuzzy_match("nope", "Model wireframe").is_none());
        assert!(fuzzy_match("", "anything").is_some());
    }

    #[test]
    fn state_open_resets_query_and_selection() {
        let mut state = QuickMenuState {
            open: false,
            query: "old".into(),
            selected: 4,
        };
        state.open();
        assert!(state.open);
        assert!(state.query.is_empty());
        assert_eq!(state.selected, 0);
        state.close();
        assert!(!state.open);
    }
}
