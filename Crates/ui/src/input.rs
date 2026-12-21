//! UI input state, hit testing, and pointer routing.

use ignit_ecs::{Entity, Events, World};

use crate::events::UiEvent;
use crate::focus;
use crate::geometry::UiPoint;
use crate::id::UiId;
use crate::node::{UiAction, UiComputed, UiDirty, UiInteraction, UiNode, UiScroll};
use crate::style::{UiCursorIcon, UiResolvedStyle};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
/// Keyboard modifier state for the current UI frame.
pub struct UiModifiers {
    /// Shift key held.
    pub shift: bool,
    /// Control key held.
    pub ctrl: bool,
    /// Alt/Option key held.
    pub alt: bool,
    /// Super/Command/Windows key held.
    pub super_key: bool,
}

impl UiModifiers {
    /// Whether no modifier key is held.
    pub fn is_empty(self) -> bool {
        !self.shift && !self.ctrl && !self.alt && !self.super_key
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
/// Semantic key code routed by the UI.
pub enum UiKey {
    /// Tab key.
    Tab,
    /// Enter/Return key.
    Enter,
    /// Escape key.
    Escape,
    /// Backspace key.
    Backspace,
    /// Delete key.
    Delete,
    /// Left arrow key.
    ArrowLeft,
    /// Right arrow key.
    ArrowRight,
    /// Up arrow key.
    ArrowUp,
    /// Down arrow key.
    ArrowDown,
    /// Home key.
    Home,
    /// End key.
    End,
    /// Page Up key.
    PageUp,
    /// Page Down key.
    PageDown,
    /// Spacebar.
    Space,
    /// Function key `F1`–`F12`, stored as its number (`1`–`12`).
    Function(u8),
    /// Physical Backquote key, independent of the keyboard layout label.
    Backquote,
    /// Text character typed this frame.
    Character(char),
}

impl UiKey {
    /// The identity used for held-key tracking.
    ///
    /// Winit reports the shifted glyph for character keys, so holding Shift
    /// while a key is down would otherwise make the release miss the entry.
    fn held(self) -> Self {
        match self {
            Self::Character(character) => Self::Character(character.to_ascii_lowercase()),
            other => other,
        }
    }
}

/// Aggregated pointer/keyboard state for one frame.
#[derive(Clone, Debug)]
pub struct UiInputState {
    /// Current pointer position in logical pixels.
    pub pointer: UiPoint,
    /// Pointer movement since the previous frame.
    pub pointer_delta: UiPoint,
    /// Primary button is currently held.
    pub primary_down: bool,
    /// Primary button was pressed this frame.
    pub primary_pressed: bool,
    /// Primary button was released this frame.
    pub primary_released: bool,
    /// Secondary button is currently held.
    pub secondary_down: bool,
    /// Secondary button was pressed this frame.
    pub secondary_pressed: bool,
    /// Secondary button was released this frame.
    pub secondary_released: bool,
    /// Middle button is currently held.
    pub middle_down: bool,
    /// Middle button was pressed this frame.
    pub middle_pressed: bool,
    /// Middle button was released this frame.
    pub middle_released: bool,
    /// Wheel scroll delta for this frame.
    pub wheel: UiPoint,
    /// Keys pressed this frame.
    pub keys_pressed: Vec<UiKey>,
    /// Keys currently held down. Unlike [`keys_pressed`](Self::keys_pressed) this
    /// survives across frames, so UIs can implement continuous input such as
    /// camera movement. Character keys are stored lowercased so a modifier
    /// change between press and release cannot strand a held key.
    pub keys_down: Vec<UiKey>,
    /// Typed text input for this frame.
    pub text: String,
    /// Active keyboard modifiers.
    pub modifiers: UiModifiers,
    /// Entity that received the most recent pointer press.
    pub pressed_entity: Option<Entity>,
}

/// One-frame snapshot of raw UI input taken before edge state is cleared.
///
/// `UiSchedule` systems that run after the core UI update still need key
/// presses, wheel deltas, and pointer press/release edges. The core clears them
/// at the end of the update; this resource keeps the same-frame copy available
/// to those systems.
#[derive(Clone, Debug, Default)]
pub struct UiFrameInput(pub UiInputState);

impl Default for UiInputState {
    fn default() -> Self {
        Self {
            pointer: UiPoint::ZERO,
            pointer_delta: UiPoint::ZERO,
            primary_down: false,
            primary_pressed: false,
            primary_released: false,
            secondary_down: false,
            secondary_pressed: false,
            secondary_released: false,
            middle_down: false,
            middle_pressed: false,
            middle_released: false,
            wheel: UiPoint::ZERO,
            keys_pressed: Vec::new(),
            keys_down: Vec::new(),
            text: String::new(),
            modifiers: UiModifiers::default(),
            pressed_entity: None,
        }
    }
}

impl UiInputState {
    /// Clears one-frame edges after routing. Persistent state (pointer,
    /// button-down, modifiers, held keys) is kept for the next frame.
    pub fn end_frame(&mut self) {
        self.pointer_delta = UiPoint::ZERO;
        self.primary_pressed = false;
        self.primary_released = false;
        self.secondary_pressed = false;
        self.secondary_released = false;
        self.middle_pressed = false;
        self.middle_released = false;
        self.wheel = UiPoint::ZERO;
        self.keys_pressed.clear();
        self.text.clear();
    }

    /// Whether `key` was pressed this frame.
    pub fn key_pressed(&self, key: UiKey) -> bool {
        self.keys_pressed.contains(&key)
    }

    /// Whether `key` is currently held down.
    pub fn key_down(&self, key: UiKey) -> bool {
        self.keys_down.contains(&key.held())
    }

    /// Records a key press edge and adds the key to the held set.
    ///
    /// Auto-repeat presses are fine; the held set does not grow.
    pub fn press_key(&mut self, key: UiKey) {
        let held = key.held();
        if !self.keys_down.contains(&held) {
            self.keys_down.push(held);
        }
        self.keys_pressed.push(key);
    }

    /// Records a key release and removes the key from the held set.
    pub fn release_key(&mut self, key: UiKey) {
        let held = key.held();
        self.keys_down.retain(|down| *down != held);
    }
}

/// What the UI consumed this frame. The game input snapshot is masked from it.
#[derive(Clone, Debug, Default)]
pub struct UiInputCapture {
    /// Whether the UI captured pointer input this frame.
    pub pointer: bool,
    /// Whether the UI captured wheel input this frame.
    pub wheel: bool,
    /// Whether the UI captured keyboard input this frame.
    pub keyboard: bool,
    /// Whether the UI captured text input this frame.
    pub text: bool,
    /// Whether the UI captured gamepad input this frame.
    pub gamepad: bool,
    /// A modal overlay owns all gameplay input while it is open.
    pub modal: bool,
    /// Cursor icon requested by the UI, if any.
    pub cursor: Option<UiCursorIcon>,
}

impl UiInputCapture {
    /// Resets all capture flags and the requested cursor.
    pub fn clear(&mut self) {
        *self = Self::default();
    }
}

#[derive(Clone, Debug)]
/// Result of hit testing a pointer position against laid-out UI nodes.
pub struct UiHit {
    /// Topmost hit entity.
    pub entity: Entity,
    /// Stable ID of the hit node.
    pub id: UiId,
    /// Computed rectangle of the hit node.
    pub rect: crate::geometry::UiRect,
}

/// Topmost enabled UI node at a point, honoring clips and z order.
pub fn hit_test(world: &World, point: UiPoint) -> Option<UiHit> {
    let computed = world.get_component_store::<UiComputed>()?;
    let nodes = world.get_component_store::<UiNode>()?;
    let interaction = world.get_component_store::<UiInteraction>();
    let widgets = world.get_component_store::<crate::widgets::UiWidget>();
    let dropdown_extras = world.get_component_store::<crate::widgets::UiDropdownExtras>();

    let mut best: Option<(i32, usize, UiHit)> = None;
    for entity in world.entities() {
        let Some(rect) = computed.get_component(entity.index) else {
            continue;
        };
        let mut hit_rect = rect.rect;
        if widgets.as_ref().is_some_and(|store| {
            store.get_component(entity.index).is_some_and(|widget| {
                matches!(
                    widget.spec,
                    crate::widgets::UiWidgetSpec::Dropdown { open: true, .. }
                )
            })
        }) && let Some(width) = dropdown_extras
            .as_ref()
            .and_then(|store| store.get_component(entity.index))
            .and_then(|extras| extras.popup_width)
        {
            hit_rect.width = width.max(hit_rect.width);
        }
        let width_hit = hit_rect != rect.rect
            && rect.visible
            && hit_rect.contains(point)
            && rect.clip.is_none_or(|clip| clip.contains(point));
        if !rect.is_hit(point) && !width_hit {
            continue;
        }
        if interaction
            .as_ref()
            .and_then(|store| store.get_component(entity.index))
            .is_some_and(|state| state.disabled)
        {
            continue;
        }
        let Some(node) = nodes.get_component(entity.index) else {
            continue;
        };
        let hit = UiHit {
            entity,
            id: node.id.clone(),
            rect: rect.rect,
        };
        let key = (rect.z_index, entity.index);
        if best.as_ref().is_none_or(|(z, index, _)| key > (*z, *index)) {
            best = Some((key.0, key.1, hit));
        }
    }
    best.map(|(_, _, hit)| {
        let Some(target) = interactive_ancestor(world, hit.entity) else {
            return hit;
        };
        let Some(rect) = computed.get_component(target.index) else {
            return hit;
        };
        let Some(node) = nodes.get_component(target.index) else {
            return hit;
        };
        UiHit {
            entity: target,
            id: node.id.clone(),
            rect: rect.rect,
        }
    })
}

/// Finds the nearest interactive ancestor for a hit. Labels and layout
/// containers should route clicks to their button/toggle/scroll parent.
fn interactive_ancestor(world: &World, entity: Entity) -> Option<Entity> {
    let nodes = world.get_component_store::<UiNode>()?;
    let widgets = world.get_component_store::<crate::widgets::UiWidget>();
    let focusable = world.get_component_store::<crate::node::UiFocusable>();
    let actions = world.get_component_store::<UiAction>();
    let scrolls = world.get_component_store::<UiScroll>();
    let mut current = Some(entity);
    while let Some(candidate) = current {
        let interactive = widgets
            .as_ref()
            .is_some_and(|store| store.get_component(candidate.index).is_some())
            || focusable
                .as_ref()
                .is_some_and(|store| store.get_component(candidate.index).is_some())
            || actions
                .as_ref()
                .is_some_and(|store| store.get_component(candidate.index).is_some())
            || scrolls
                .as_ref()
                .is_some_and(|store| store.get_component(candidate.index).is_some());
        if interactive {
            return Some(candidate);
        }
        current = nodes
            .get_component(candidate.index)
            .and_then(|node| node.parent);
    }
    None
}

/// Whether an open dropdown owns the wheel for this hit entity.
///
/// The dropdown scrolls its own option list instead of the surrounding panel.
fn open_dropdown_at(world: &World, entity: Entity) -> bool {
    let nodes = world.get_component_store::<UiNode>();
    let widgets = world.get_component_store::<crate::widgets::UiWidget>();
    let mut current = Some(entity);
    while let Some(candidate) = current {
        if widgets.as_ref().is_some_and(|store| {
            store.get_component(candidate.index).is_some_and(|widget| {
                matches!(
                    widget.spec,
                    crate::widgets::UiWidgetSpec::Dropdown { open: true, .. }
                )
            })
        }) {
            return true;
        }
        current = nodes
            .as_ref()
            .and_then(|store| store.get_component(candidate.index))
            .and_then(|node| node.parent);
    }
    false
}

fn scroll_ancestor(world: &World, entity: Entity) -> Option<Entity> {
    let nodes = world.get_component_store::<UiNode>()?;
    let scrolls = world.get_component_store::<UiScroll>()?;
    let mut current = Some(entity);
    while let Some(candidate) = current {
        if scrolls.get_component(candidate.index).is_some() {
            return Some(candidate);
        }
        current = nodes
            .get_component(candidate.index)
            .and_then(|node| node.parent);
    }
    None
}

fn is_numeric_drag_field(world: &World, entity: Entity) -> bool {
    world
        .get_component_store::<crate::widgets::UiWidget>()
        .is_some_and(|store| {
            store.get_component(entity.index).is_some_and(|widget| {
                matches!(
                    &widget.spec,
                    crate::widgets::UiWidgetSpec::TextBox {
                        drag_step: Some(_),
                        ..
                    }
                )
            })
        })
}

/// Routes pointer/click/scroll input and emits UI events.
pub fn process_pointer(
    world: &mut World,
    input: &mut UiInputState,
    capture: &mut UiInputCapture,
) -> Option<UiHit> {
    let hit = hit_test(world, input.pointer);
    let hit_entity = hit.as_ref().map(|hit| hit.entity);

    {
        let mut interactions = world.get_component_store_mut::<UiInteraction>();
        if let Some(store) = interactions.as_mut() {
            let store = store.get_mut_store();
            for entity in world.entities() {
                if let Some(interaction) = store.get_component_mut(entity.index) {
                    interaction.hovered = Some(entity) == hit_entity;
                    interaction.pointer_inside = Some(entity) == hit_entity;
                    interaction.pressed = Some(entity) == hit_entity && input.primary_down;
                }
            }
        }
    }

    if let Some(hit) = &hit {
        if input.primary_pressed {
            if let Some(mut events) = world.get_resource_mut::<Events<UiEvent>>() {
                events.send(UiEvent::Press {
                    entity: hit.entity,
                    id: hit.id.clone(),
                });
            }
            input.pressed_entity = Some(hit.entity);
            focus::focus_entity(world, hit.entity);
        }
        if input.primary_released {
            let action = world
                .get_component_store::<UiAction>()
                .and_then(|store| store.get_component(hit.entity.index).cloned());
            if let Some(mut events) = world.get_resource_mut::<Events<UiEvent>>() {
                events.send(UiEvent::Release {
                    entity: hit.entity,
                    id: hit.id.clone(),
                });
                if input.pressed_entity == Some(hit.entity) {
                    events.send(UiEvent::Click {
                        entity: hit.entity,
                        id: hit.id.clone(),
                    });
                    if let Some(action) = action {
                        events.send(UiEvent::Action {
                            entity: hit.entity,
                            id: hit.id.clone(),
                            action,
                        });
                    }
                }
            }
            input.pressed_entity = None;
        }

        if input.wheel != UiPoint::ZERO
            && !open_dropdown_at(world, hit.entity)
            && !is_numeric_drag_field(world, hit.entity)
            && let Some(scroll_entity) = scroll_ancestor(world, hit.entity)
            && let Some(mut scroll) = world
                .get_component_store_mut::<UiScroll>()
                .and_then(|store| store.get_component(scroll_entity.index).copied())
        {
            scroll.offset.x = (scroll.offset.x + input.wheel.x).round();
            scroll.offset.y = (scroll.offset.y + input.wheel.y).round();
            scroll.clamp();
            if let Some(store) = world.get_component_store_mut::<UiScroll>().as_mut() {
                store.get_mut_store().attach(scroll_entity.index, scroll);
            }
            if let Some(store) = world.get_component_store_mut::<UiDirty>() {
                let store = store.get_mut_store();
                let next = store
                    .get_component(scroll_entity.index)
                    .copied()
                    .unwrap_or_default()
                    | UiDirty::LAYOUT;
                store.attach(scroll_entity.index, next);
            }
            if let Some(mut events) = world.get_resource_mut::<Events<UiEvent>>() {
                let id = world
                    .get_component_store::<UiNode>()
                    .and_then(|store| {
                        store
                            .get_component(scroll_entity.index)
                            .map(|node| node.id.clone())
                    })
                    .unwrap_or_default();
                events.send(UiEvent::Scroll {
                    entity: scroll_entity,
                    id,
                    delta: input.wheel,
                });
            }
        }

        let cursor = world
            .get_component_store::<UiResolvedStyle>()
            .and_then(|store| {
                store
                    .get_component(hit.entity.index)
                    .map(|style| style.cursor)
            })
            .unwrap_or_default();
        capture.pointer = true;
        capture.wheel = input.wheel != UiPoint::ZERO;
        capture.cursor = Some(cursor);
    } else if input.primary_released {
        input.pressed_entity = None;
    }

    hit
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn held_keys_survive_end_frame() {
        let mut input = UiInputState::default();
        input.press_key(UiKey::Character('w'));
        assert!(input.key_down(UiKey::Character('w')));
        assert!(input.key_pressed(UiKey::Character('w')));

        input.end_frame();
        assert!(input.key_down(UiKey::Character('w')));
        assert!(!input.key_pressed(UiKey::Character('w')));

        input.release_key(UiKey::Character('w'));
        assert!(!input.key_down(UiKey::Character('w')));
    }

    #[test]
    fn held_keys_ignore_the_shift_case() {
        let mut input = UiInputState::default();
        input.press_key(UiKey::Character('W'));
        assert!(input.key_down(UiKey::Character('w')));
        input.release_key(UiKey::Character('W'));
        assert!(!input.key_down(UiKey::Character('w')));
    }

    #[test]
    fn repeated_presses_do_not_duplicate_held_keys() {
        let mut input = UiInputState::default();
        input.press_key(UiKey::Character('a'));
        input.press_key(UiKey::Character('a'));
        assert_eq!(input.keys_down, vec![UiKey::Character('a')]);
        assert_eq!(input.keys_pressed.len(), 2);
    }
}
