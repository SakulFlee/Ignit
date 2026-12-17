//! Alt-key cursor grab toggle system.

use ignit_ecs_bridge::{CursorGrabState, EngineEvent, EngineEvents, InputSnapshot};
use ignit_input::{InputButton, InputState};
use winit::keyboard::{KeyCode, PhysicalKey};

use ignit_ecs::{Commands, ComponentAccess, System, World};

/// Toggles cursor grab on Alt press.
///
/// Tracks the previous frame's Alt state for edge detection so the toggle
/// only fires once per press. Pushes [`EngineEvent::CursorGrabbed`] and
/// [`EngineEvent::CursorVisible`] events; the runtime processes them after
/// schedules complete. Also updates [`CursorGrabState`] so the camera
/// controller can skip mouse rotation when the cursor is free.
pub struct CursorToggle {
    grabbed: bool,
    was_pressed: bool,
    access: ComponentAccess,
}

impl CursorToggle {
    /// Creates a cursor toggle initialized with `initially_grabbed`.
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
        Self {
            grabbed: initially_grabbed,
            was_pressed: false,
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
        // Sync with ECS state so we stay in sync if other code modifies
        // CursorGrabState outside of CursorToggle.
        if let Some(state) = world.get_resource::<CursorGrabState>() {
            self.grabbed = state.0;
        }

        let input = match world.get_resource::<InputSnapshot>() {
            Some(i) => i,
            None => return,
        };

        let alt_pressed = is_toggle_pressed(&input.0);

        // Edge detection: toggle only on fresh press (not held)
        if alt_pressed && !self.was_pressed {
            self.grabbed = !self.grabbed;
            if let Some(mut events) = world.get_resource_mut::<EngineEvents>() {
                events.0.push(EngineEvent::CursorGrabbed(self.grabbed));
                events.0.push(EngineEvent::CursorVisible(!self.grabbed));
            }
            // Expose grab state to other systems (e.g. camera controller)
            if let Some(mut state) = world.get_resource_mut::<CursorGrabState>() {
                state.0 = self.grabbed;
            }
        }
        self.was_pressed = alt_pressed;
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
