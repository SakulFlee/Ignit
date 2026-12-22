//! Alt-key temporary cursor release system.

use ignit_ecs_bridge::{CursorGrabState, EngineEvent, EngineEvents, InputSnapshot};
use ignit_input::{InputButton, InputState};
use winit::keyboard::{KeyCode, PhysicalKey};

use ignit_ecs::{Commands, ComponentAccess, System, World};

/// Releases a grabbed cursor while Alt is held and restores it on release.
///
/// Holding Alt temporarily frees the cursor for menu or editor work; releasing
/// Alt returns to the previous grab state. This never grabs a cursor that was
/// already free (for example while the editor overlay owns the pointer).
/// Pushes [`EngineEvent::CursorGrabbed`] and [`EngineEvent::CursorVisible`]
/// events; the runtime processes them after schedules complete. Also updates
/// [`CursorGrabState`] so the camera controller can skip mouse rotation while
/// the cursor is free.
pub struct CursorToggle {
    was_pressed: bool,
    grab_on_release: Option<bool>,
    access: ComponentAccess,
}

impl CursorToggle {
    /// Creates the cursor-release system.
    ///
    /// `initially_grabbed` is kept for API compatibility; the live
    /// [`CursorGrabState`] resource is authoritative.
    ///
    /// # Example
    ///
    /// ```
    /// use ignit_app::CursorToggle;
    /// use ignit_ecs::System;
    ///
    /// let toggle = CursorToggle::new(false);
    /// assert_eq!(toggle.name(), "cursor_toggle");
    /// ```
    pub fn new(initially_grabbed: bool) -> Self {
        let _ = initially_grabbed;
        Self {
            was_pressed: false,
            grab_on_release: None,
            access: ComponentAccess::new(),
        }
    }
}

impl System for CursorToggle {
    fn name(&self) -> &str {
        "cursor_toggle"
    }

    fn access(&self) -> &ComponentAccess {
        &self.access
    }

    fn run(&mut self, world: &World, _commands: &mut Commands) {
        let input = match world.get_resource::<InputSnapshot>() {
            Some(i) => i,
            None => return,
        };
        let alt_pressed = is_toggle_pressed(&input.0);
        if alt_pressed && !self.was_pressed {
            let current = world
                .get_resource::<CursorGrabState>()
                .map(|state| state.0)
                .unwrap_or(false);
            if current {
                self.grab_on_release = Some(true);
                set_grabbed(world, false);
            }
        } else if !alt_pressed
            && self.was_pressed
            && let Some(previous) = self.grab_on_release.take()
        {
            let current = world
                .get_resource::<CursorGrabState>()
                .map(|state| state.0)
                .unwrap_or(false);
            if !current {
                set_grabbed(world, previous);
            }
        }
        self.was_pressed = alt_pressed;
    }
}

fn set_grabbed(world: &World, grabbed: bool) {
    if let Some(mut events) = world.get_resource_mut::<EngineEvents>() {
        events.0.push(EngineEvent::CursorGrabbed(grabbed));
        events.0.push(EngineEvent::CursorVisible(!grabbed));
    }
    if let Some(mut state) = world.get_resource_mut::<CursorGrabState>() {
        state.0 = grabbed;
    }
}

fn is_toggle_pressed(input: &InputState) -> bool {
    [KeyCode::AltLeft, KeyCode::AltRight].iter().any(|key| {
        input
            .button_state_any(&InputButton::Keyboard(PhysicalKey::Code(*key)))
            .map(|(_, pressed)| pressed)
            .unwrap_or(false)
    })
}
