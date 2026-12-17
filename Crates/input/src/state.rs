use cgmath::{InnerSpace, Vector2, Zero};
use hashbrown::HashMap;
use log::warn;
use winit::dpi::PhysicalSize;
use winit::event::{ElementState, MouseScrollDelta, TouchPhase};

#[cfg(feature = "gamepad_input")]
use crate::GamepadAxisComponent;
use crate::{InputAxis, InputButton, InputEvent, InputId};

/// Radial dead zone for analog sticks. Controllers such as the Steam Deck
/// built-in pad rest slightly off-center; without this, camera look and
/// movement drift while the sticks are untouched.
#[cfg(feature = "gamepad_input")]
pub const GAMEPAD_STICK_DEADZONE: f64 = 0.15;

/// Per-frame snapshot of keyboard, mouse, touch, and gamepad input.
///
/// Feed [`InputEvent`]s into [`handle_event`](Self::handle_event), read button
/// and axis state through the `button_state_*` / `delta_state_*` accessors, and
/// call [`reset_deltas`](Self::reset_deltas) at the end of each frame so
/// relative motion accumulates per frame instead of forever.
#[derive(Debug, Clone)]
pub struct InputState {
    button_states: HashMap<InputId, HashMap<InputButton, bool>>,
    delta_states: HashMap<InputId, HashMap<InputAxis, Vector2<f64>>>,
    mouse_cursor_position_state: Vector2<f64>,
    /// Current position (window pixels) of each active finger, keyed by winit touch id.
    touch_positions: HashMap<u64, Vector2<f64>>,
    /// Position (window pixels) where each active finger first touched down.
    /// Used to implement origin-based (absolute) virtual joysticks.
    touch_origins: HashMap<u64, Vector2<f64>>,
    /// Accumulated movement delta (window pixels) of each finger since the last frame reset.
    touch_deltas: HashMap<u64, Vector2<f64>>,
    /// Whether any touch event has ever been observed — used to detect that
    /// the running platform actually reports touch input (e.g. Android/iOS).
    seen_touch: bool,
    /// Whether the most recent touch, keyboard, or gamepad input event was a
    /// touch event. Mouse events are ignored so touch-emulated pointer events
    /// do not hide the touch controls.
    last_input_was_touch: bool,
    surface_size: Option<Vector2<u64>>,
}

impl Default for InputState {
    fn default() -> Self {
        Self::new()
    }
}

impl InputState {
    /// Creates empty input state with no buttons, axes, touches, or surface
    /// size recorded yet.
    pub fn new() -> Self {
        Self {
            button_states: HashMap::new(),
            delta_states: HashMap::new(),
            mouse_cursor_position_state: Vector2::zero(),
            touch_positions: HashMap::new(),
            touch_origins: HashMap::new(),
            touch_deltas: HashMap::new(),
            seen_touch: false,
            last_input_was_touch: false,
            surface_size: None,
        }
    }

    /// Build the per-frame snapshot handed to the ECS as `InputSnapshot`.
    ///
    /// The two delta maps are cleared at the end of every frame anyway, so
    /// they are *moved* out rather than deep-cloned; the persistent maps and
    /// scalars are cloned. That keeps the per-frame cost of publishing input
    /// to systems down to a handful of small map clones instead of cloning
    /// every map in [`InputState`].
    ///
    /// Built as a struct literal on purpose: adding a field to `InputState`
    /// is a compile error here (E0063) rather than a silently dropped value.
    /// A `from_parts`-style constructor would have silently dropped the
    /// touch fields when they were added, breaking touch camera control and
    /// the on-screen joystick with no compile or test failure.
    pub fn take_snapshot(&mut self) -> Self {
        // Mouse and scroll axes accumulate per frame, so move them out. Gamepad
        // sticks and triggers are absolute state like buttons: backends only
        // emit events when the value changes, so clone them into the snapshot
        // and keep them live for frames with no new event. Moving them out
        // would drop a held stick after one frame.
        let delta_states = self
            .delta_states
            .iter()
            .map(|(input_id, axes)| (*input_id, axes.clone()))
            .collect();
        for axes in self.delta_states.values_mut() {
            axes.retain(|axis, _| {
                !matches!(axis, InputAxis::MouseMovement | InputAxis::MouseScrollWheel)
            });
        }
        self.delta_states.retain(|_, axes| !axes.is_empty());

        Self {
            button_states: self.button_states.clone(),
            delta_states,
            mouse_cursor_position_state: self.mouse_cursor_position_state,
            touch_positions: self.touch_positions.clone(),
            touch_origins: self.touch_origins.clone(),
            touch_deltas: std::mem::take(&mut self.touch_deltas),
            seen_touch: self.seen_touch,
            last_input_was_touch: self.last_input_was_touch,
            surface_size: self.surface_size,
        }
    }

    /// Clears accumulated mouse movement, scroll, and touch deltas while
    /// preserving button state and touch positions/origins.
    pub fn reset_deltas(&mut self) {
        self.delta_states.iter_mut().for_each(|(_, state)| {
            state
                .iter_mut()
                .filter(|(axis, _)| {
                    InputAxis::MouseMovement.eq(axis) || InputAxis::MouseScrollWheel.eq(axis)
                })
                .for_each(|(_, delta)| *delta = Vector2::zero())
        });
        self.touch_deltas.clear();
    }

    /// Drops all game input state.
    ///
    /// Used while a debug text field has keyboard focus, so typing cannot also
    /// drive the player or camera. The cursor position and surface metadata are
    /// kept because they are not input gestures.
    pub fn clear(&mut self) {
        self.button_states.clear();
        self.delta_states.clear();
        self.touch_positions.clear();
        self.touch_origins.clear();
        self.touch_deltas.clear();
    }

    /// Drops gamepad button and axis state while keeping keyboard/mouse input.
    pub fn clear_gamepad(&mut self) {
        #[cfg(feature = "gamepad_input")]
        {
            self.button_states
                .retain(|id, _| !matches!(id, InputId::Gamepad(_)));
            self.delta_states
                .retain(|id, _| !matches!(id, InputId::Gamepad(_)));
        }
    }

    /// Updates button, axis, cursor, and touch state from one [`InputEvent`].
    ///
    /// Relative mouse motion and wheel input accumulate in the axis maps;
    /// gamepad sticks/triggers store the current deflection; touch presses
    /// record origins and positions and release removes them.
    #[allow(clippy::type_complexity)]
    pub fn handle_event(&mut self, input_event: InputEvent) {
        let (input_id, input_button_state, input_axis_state): (
            InputId,
            Option<(InputButton, bool)>,
            Option<(InputAxis, Vector2<f64>)>,
        ) = match input_event {
            InputEvent::KeyboardButton {
                device_id,
                event,
                is_synthetic,
            } => {
                if !is_synthetic && event.state == ElementState::Pressed {
                    self.last_input_was_touch = false;
                }
                (
                    InputId::KeyboardOrMouse(device_id),
                    Some((
                        InputButton::Keyboard(event.physical_key),
                        event.state == ElementState::Pressed,
                    )),
                    None,
                )
            }
            InputEvent::MouseButton {
                device_id,
                state,
                button,
            } => (
                InputId::KeyboardOrMouse(device_id),
                Some((InputButton::Mouse(button), state == ElementState::Pressed)),
                None,
            ),
            InputEvent::MouseWheel {
                device_id,
                delta,
                phase: _,
            } => {
                let vector_delta = match delta {
                    MouseScrollDelta::LineDelta(x, y) => Vector2::new(x as f64, -y as f64),
                    MouseScrollDelta::PixelDelta(physical_position) => {
                        Vector2::new(physical_position.x, -physical_position.y)
                    }
                };

                (
                    InputId::KeyboardOrMouse(device_id),
                    None,
                    Some((InputAxis::MouseScrollWheel, vector_delta)),
                )
            }
            InputEvent::MouseMovedPosition {
                device_id: _,
                position,
            } => {
                let vector_delta = Vector2::new(position.x, position.y);

                self.mouse_cursor_position_state = vector_delta;
                return;
            }
            InputEvent::MouseMovedDelta { device_id, delta } => {
                let vector_delta = Vector2::new(delta.0, delta.1);

                (
                    InputId::KeyboardOrMouse(device_id),
                    None,
                    Some((InputAxis::MouseMovement, vector_delta)),
                )
            }
            InputEvent::Touch {
                device_id,
                phase,
                location,
                id,
                force: _,
            } => {
                self.seen_touch = true;
                self.last_input_was_touch = true;
                let position = Vector2::new(location.x, location.y);
                let input_id = InputId::Touch(device_id);
                let input_button = InputButton::Touch(id);

                match phase {
                    TouchPhase::Started => {
                        self.touch_positions.insert(id, position);
                        self.touch_origins.insert(id, position);
                        self.touch_deltas.remove(&id);
                        self.button_states
                            .entry(input_id)
                            .or_default()
                            .insert(input_button, true);
                    }
                    TouchPhase::Moved => {
                        if let Some(&previous) = self.touch_positions.get(&id) {
                            let delta = position - previous;
                            *self.touch_deltas.entry(id).or_insert(Vector2::zero()) += delta;
                        }
                        self.touch_positions.insert(id, position);
                    }
                    TouchPhase::Ended | TouchPhase::Cancelled => {
                        self.touch_positions.remove(&id);
                        self.touch_origins.remove(&id);
                        self.touch_deltas.remove(&id);
                        self.button_states
                            .entry(input_id)
                            .or_default()
                            .insert(input_button, false);
                    }
                }
                return;
            }
            #[cfg(feature = "gamepad_input")]
            InputEvent::GamepadButton {
                gamepad_id,
                button,
                pressed,
            } => {
                if pressed {
                    self.last_input_was_touch = false;
                }
                (
                    InputId::Gamepad(gamepad_id),
                    Some((InputButton::Gamepad(button), pressed)),
                    None,
                )
            }
            #[cfg(feature = "gamepad_input")]
            InputEvent::GamepadAxis {
                gamepad_id,
                axis,
                delta,
            } => {
                if delta.magnitude2() > 0.01 {
                    self.last_input_was_touch = false;
                }
                let x = delta.x.clamp(-1.0, 1.0);
                let y = delta.y.clamp(-1.0, 1.0);
                let input_id = InputId::Gamepad(gamepad_id);
                {
                    let vector = self
                        .delta_states
                        .entry(input_id)
                        .or_default()
                        .entry(axis)
                        .or_insert_with(Vector2::zero);
                    let x_valid = x.abs() > 0.0001;
                    let y_valid = y.abs() > 0.0001;
                    if x_valid && y_valid {
                        *vector = Vector2::new(y, x);
                    } else if x_valid {
                        vector.y = x;
                    } else if y_valid {
                        vector.x = y;
                    } else {
                        *vector = Vector2::zero();
                    }
                }
                self.apply_gamepad_deadzone(input_id, axis);
                return;
            }
            #[cfg(feature = "gamepad_input")]
            InputEvent::GamepadAxisValue {
                gamepad_id,
                axis,
                component,
                value,
            } => {
                if value.abs() > 0.01 {
                    self.last_input_was_touch = false;
                }
                let clamped = value.clamp(-1.0, 1.0);
                let input_id = InputId::Gamepad(gamepad_id);
                {
                    let vector = self
                        .delta_states
                        .entry(input_id)
                        .or_default()
                        .entry(axis)
                        .or_insert_with(Vector2::zero);
                    match component {
                        GamepadAxisComponent::X => vector.y = clamped,
                        GamepadAxisComponent::Y => vector.x = clamped,
                    }
                }
                self.apply_gamepad_deadzone(input_id, axis);
                return;
            }
            _ => return,
        };

        if let Some((button, pressed)) = input_button_state {
            self.button_states
                .entry(input_id)
                .or_insert(HashMap::new())
                .entry(button)
                .and_modify(|x| *x = pressed)
                .or_insert(pressed);
        } else if let Some((axis, delta)) = input_axis_state {
            let flipped_delta = if InputAxis::MouseMovement.eq(&axis) {
                if let Some(surface_size) = self.surface_size {
                    let half_surface_x = surface_size.x as f64 / 2.0;
                    let half_surface_y = surface_size.y as f64 / 2.0;

                    let new_delta_x = -delta.y / half_surface_x;
                    let new_delta_y = delta.x / half_surface_y;

                    Vector2::new(new_delta_x, new_delta_y)
                } else {
                    warn!("No surface size received yet! Won't normalize input deltas.");
                    Vector2::new(-delta.y, delta.x)
                }
            } else if InputAxis::MouseScrollWheel.eq(&axis) {
                Vector2::new(-delta.y, delta.x)
            } else {
                Vector2::new(delta.y.clamp(-1.0, 1.0), delta.x.clamp(-1.0, 1.0))
            };
            self.delta_states
                .entry(input_id)
                .or_insert(HashMap::new())
                .entry(axis)
                .and_modify(|x| match axis {
                    InputAxis::MouseMovement | InputAxis::MouseScrollWheel => *x += flipped_delta,
                    #[cfg(feature = "gamepad_input")]
                    InputAxis::GamepadLeftStick
                    | InputAxis::GamepadRightStick
                    | InputAxis::GamepadTrigger => {
                        let x_valid = flipped_delta.x.abs() > 0.0001;
                        let y_valid = flipped_delta.y.abs() > 0.0001;

                        if x_valid && y_valid {
                            *x = flipped_delta;
                        } else if x_valid {
                            x.x = flipped_delta.x;
                        } else if y_valid {
                            x.y = flipped_delta.y;
                        } else {
                            *x = Vector2::zero();
                        }
                    }
                })
                .or_insert(flipped_delta);
        }
    }

    #[cfg(feature = "gamepad_input")]
    fn apply_gamepad_deadzone(&mut self, input_id: InputId, axis: InputAxis) {
        if !matches!(
            axis,
            InputAxis::GamepadLeftStick | InputAxis::GamepadRightStick
        ) {
            return;
        }
        if let Some(vector) = self
            .delta_states
            .get_mut(&input_id)
            .and_then(|states| states.get_mut(&axis))
            && vector.magnitude() < GAMEPAD_STICK_DEADZONE
        {
            *vector = Vector2::zero();
        }
    }

    /// Last absolute mouse cursor position in physical window pixels.
    pub fn mouse_cursor_position_state(&self) -> Vector2<f64> {
        self.mouse_cursor_position_state
    }

    /// Current position of the active finger `finger_id`, if it is touching.
    pub fn touch_position(&self, finger_id: u64) -> Option<Vector2<f64>> {
        self.touch_positions.get(&finger_id).copied()
    }

    /// Position where the active finger `finger_id` first touched down.
    pub fn touch_origin(&self, finger_id: u64) -> Option<Vector2<f64>> {
        self.touch_origins.get(&finger_id).copied()
    }

    /// Accumulated movement delta of the active finger `finger_id` since the
    /// last [`reset_deltas`](Self::reset_deltas).
    pub fn touch_delta(&self, finger_id: u64) -> Option<Vector2<f64>> {
        self.touch_deltas.get(&finger_id).copied()
    }

    /// Positions of all currently active fingers, keyed by winit touch id.
    pub fn touch_positions(&self) -> HashMap<u64, Vector2<f64>> {
        self.touch_positions.clone()
    }

    /// Press-down positions of all currently active fingers, keyed by winit touch id.
    pub fn touch_origins(&self) -> HashMap<u64, Vector2<f64>> {
        self.touch_origins.clone()
    }

    /// Whether any finger is currently touching the screen.
    pub fn has_active_touches(&self) -> bool {
        !self.touch_positions.is_empty()
    }

    /// Whether the platform has ever reported touch events.
    ///
    /// `false` on platforms that only report keyboard/mouse (e.g. desktop),
    /// `true` once any touch has been seen on a touch-capable device.
    pub fn has_seen_touch(&self) -> bool {
        self.seen_touch
    }

    /// Whether touch is the most recently used input source.
    ///
    /// This starts `false`, becomes `true` on any touch event, and is cleared
    /// by hardware keyboard or gamepad input. Mouse events are intentionally
    /// ignored because touchscreens can synthesize pointer events. Overlays
    /// such as the touch joystick use this to disappear while a keyboard or
    /// controller is being used and return when the screen is touched again.
    pub fn last_input_was_touch(&self) -> bool {
        self.last_input_was_touch
    }

    /// Number of fingers currently touching the screen.
    pub fn active_touch_count(&self) -> usize {
        self.touch_positions.len()
    }

    /// The most recently reported window (surface) size in physical pixels.
    pub fn surface_size(&self) -> Option<Vector2<u64>> {
        self.surface_size
    }

    /// Pressed state of `input_button` on the device identified by
    /// `input_id`, or `None` if that button has not been seen on the device.
    pub fn button_state_specific(
        &self,
        input_button: &InputButton,
        input_id: InputId,
    ) -> Option<bool> {
        self.button_states
            .get(&input_id)
            .and_then(|x| x.get(input_button))
            .cloned()
    }

    /// First device that has reported `input_button`, paired with its pressed
    /// state.
    pub fn button_state_any(&self, input_button: &InputButton) -> Option<(InputId, bool)> {
        self.button_states
            .iter()
            .find(|(_, state)| state.contains_key(input_button))
            .and_then(|(input_id, state)| {
                state.get(input_button).map(|pressed| (*input_id, *pressed))
            })
    }

    /// Pressed state and owning device for each requested button that has
    /// been seen.
    pub fn button_state_many(
        &self,
        input_buttons: &[&InputButton],
    ) -> HashMap<InputButton, (InputId, bool)> {
        self.button_states
            .iter()
            .flat_map(|(input_id, state)| {
                input_buttons.iter().filter_map(|&input_button| {
                    state
                        .get(input_button)
                        .map(|pressed| (*input_button, (*input_id, *pressed)))
                })
            })
            .collect()
    }

    /// Every device that has reported `input_button`, paired with its pressed
    /// state.
    pub fn button_state_all(&self, input_button: &InputButton) -> Vec<(InputId, bool)> {
        self.button_states
            .iter()
            .filter(|(_, state)| state.contains_key(input_button))
            .filter_map(|(input_id, state)| {
                state.get(input_button).map(|pressed| (*input_id, *pressed))
            })
            .collect()
    }

    /// Current delta/deflection of `input_axis` on `input_id`, if present.
    pub fn delta_state_specific(
        &self,
        input_axis: &InputAxis,
        input_id: InputId,
    ) -> Option<Vector2<f64>> {
        self.delta_states
            .get(&input_id)
            .and_then(|x| x.get(input_axis))
            .cloned()
    }

    /// First device reporting `input_axis`, paired with its delta/deflection.
    pub fn delta_state_any(&self, input_axis: &InputAxis) -> Option<(InputId, Vector2<f64>)> {
        self.delta_states
            .iter()
            .find(|(_, state)| state.contains_key(input_axis))
            .and_then(|(input_id, state)| state.get(input_axis).map(|delta| (*input_id, *delta)))
    }

    /// [`delta_state_any`](Self::delta_state_any) scaled to `[-1.0, 1.0]` by
    /// the given window size (half-extents in `window_size`).
    pub fn delta_state_any_normalized(
        &self,
        input_axis: &InputAxis,
        window_size: Vector2<u32>,
    ) -> Option<(InputId, Vector2<f64>)> {
        if let Some((id, delta_state)) = self.delta_state_any(input_axis) {
            let half_width = window_size.x as f64 / 2.0;
            let half_height = window_size.y as f64 / 2.0;

            let delta_normalized_x = delta_state.x / half_width;
            let delta_normalized_y = delta_state.y / half_height;

            return Some((id, Vector2::new(delta_normalized_x, delta_normalized_y)));
        }

        None
    }

    /// Every device reporting `input_axis`, paired with its delta/deflection.
    pub fn delta_state_all(&self, input_axis: &InputAxis) -> Vec<(InputId, Vector2<f64>)> {
        self.delta_states
            .iter()
            .filter(|(_, state)| state.contains_key(input_axis))
            .filter_map(|(input_id, state)| state.get(input_axis).map(|delta| (*input_id, *delta)))
            .collect()
    }

    /// Delta/deflection and owning device for each requested axis that has
    /// been seen.
    pub fn delta_state_many(
        &self,
        input_axises: &[&InputAxis],
    ) -> HashMap<InputAxis, (InputId, Vector2<f64>)> {
        self.delta_states
            .iter()
            .filter_map(|(input_id, state)| {
                input_axises.iter().find_map(|&input_axis| {
                    state
                        .get(input_axis)
                        .map(|pressed| (*input_axis, (*input_id, *pressed)))
                })
            })
            .collect()
    }

    /// Resolves a 2D movement vector from an optional analog axis or from
    /// forward/backward/left/right buttons.
    ///
    /// Returns `(true, vector)` when a non-zero analog axis is active, or
    /// `(false, vector)` when the button combination produced the vector.
    pub fn movement_vector(
        &self,
        input_axis: Option<&InputAxis>,
        input_button_forward: &InputButton,
        input_button_backward: &InputButton,
        input_button_left: &InputButton,
        input_button_right: &InputButton,
    ) -> (bool, Vector2<f64>) {
        let gamepad_deltas = input_axis.and_then(|axis| self.delta_state_any(axis));
        if let Some((_, delta)) = gamepad_deltas
            && !delta.is_zero()
        {
            return (true, delta);
        }

        let mut movement = Vector2::zero();
        let button_state = self.button_state_many(&[
            input_button_forward,
            input_button_backward,
            input_button_left,
            input_button_right,
        ]);
        for (button, (_, pressed)) in button_state.iter() {
            if !pressed {
                continue;
            }

            if button == input_button_forward {
                movement.x += 1.0;
            } else if button == input_button_backward {
                movement.x -= 1.0;
            } else if button == input_button_left {
                movement.y -= 1.0;
            } else if button == input_button_right {
                movement.y += 1.0;
            }
        }

        (false, movement)
    }

    /// Resolves a camera look vector from an optional gamepad axis, falling
    /// back to mouse movement.
    ///
    /// Returns `(true, vector)` when the gamepad axis is active, or
    /// `(false, vector)` for mouse/zero input.
    pub fn view_vector(&self, gamepad_input_axis: Option<&InputAxis>) -> (bool, Vector2<f64>) {
        let gamepad_deltas = gamepad_input_axis.and_then(|axis| self.delta_state_any(axis));
        if let Some((_, delta)) = gamepad_deltas
            && !delta.is_zero()
        {
            return (true, delta);
        }

        if let Some((_, delta)) = self.delta_state_any(&InputAxis::MouseMovement) {
            return (false, delta);
        }

        (false, Vector2::zero())
    }

    /// Records the physical surface size used to normalize mouse and touch
    /// gestures.
    pub fn surface_resize(&mut self, size: PhysicalSize<u32>) {
        self.surface_size = Some(Vector2::new(size.width as u64, size.height as u64));
    }

    /// Resolve the engine's default touch control scheme from the current
    /// touch state (see [`TouchGesture`]), using the default joystick
    /// radius/dead-zone.
    ///
    /// The screen is split in half: the **left half** acts as a virtual
    /// joystick for movement (origin = finger down point), the **right half**
    /// as a drag-to-look zone. When multiple fingers are on a half, the
    /// lowest finger id wins so assignment is deterministic.
    pub fn touch_gesture(&self) -> TouchGesture {
        self.touch_gesture_with_config(TOUCH_JOYSTICK_RADIUS, TOUCH_JOYSTICK_DEADZONE)
    }

    /// Like [`InputState::touch_gesture`], but with a custom joystick
    /// `radius` and `deadzone` (window pixels). Callers that both control the
    /// camera and draw the joystick UI should pass the same values so the
    /// visuals and movement agree.
    pub fn touch_gesture_with_config(&self, radius: f64, deadzone: f64) -> TouchGesture {
        let Some(size) = self.surface_size else {
            return TouchGesture::default();
        };
        let half_width = size.x as f64 / 2.0;

        let mut move_finger: Option<u64> = None;
        let mut look_finger: Option<u64> = None;
        for &id in self.touch_origins.keys() {
            let origin = self
                .touch_origins
                .get(&id)
                .copied()
                .unwrap_or(Vector2::zero());
            if origin.x < half_width {
                if move_finger.is_none_or(|current| id < current) {
                    move_finger = Some(id);
                }
            } else if look_finger.is_none_or(|current| id < current) {
                look_finger = Some(id);
            }
        }

        let mut gesture = TouchGesture {
            active: self.has_active_touches(),
            ..TouchGesture::default()
        };

        if let Some(finger) = move_finger {
            let origin = self.touch_origin(finger).unwrap_or(Vector2::zero());
            let position = self.touch_position(finger).unwrap_or(origin);
            gesture.joystick_origin = Some(origin);
            gesture.joystick_position = Some(position);

            let offset = position - origin;
            let length = offset.magnitude();
            let clamped = if length > radius {
                offset * (radius / length)
            } else {
                offset
            };
            let magnitude = clamped.magnitude();
            let clamped = if magnitude < deadzone {
                Vector2::zero()
            } else {
                clamped
            };
            // x: screen-right = strafe right; y: screen-down = backwards, so negate.
            gesture.move_vector = Vector2::new(clamped.x / radius, -clamped.y / radius);
        }

        if let Some(finger) = look_finger {
            gesture.look_delta = self.touch_delta(finger).unwrap_or(Vector2::zero());
        }

        gesture
    }
}

/// Radius (in window pixels) defining full deflection of the virtual joystick.
pub const TOUCH_JOYSTICK_RADIUS: f64 = 70.0;

/// Dead-zone radius (in window pixels) below which the joystick reports no movement.
pub const TOUCH_JOYSTICK_DEADZONE: f64 = 10.0;

/// Result of resolving the default touch control scheme (see
/// [`InputState::touch_gesture`]). Shared between the touch camera controller
/// and the on-screen joystick overlay so both always agree on the active
/// movement/look fingers.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TouchGesture {
    /// Whether any finger is touching the screen.
    pub active: bool,
    /// Normalized joystick deflection of the movement finger: `x` = strafe
    /// right, `y` = forward (positive when dragging up). Ranges in `[-1.0, 1.0]`.
    pub move_vector: Vector2<f64>,
    /// Per-frame pixel delta of the look finger (x = horizontal, y = vertical,
    /// in screen coordinates).
    pub look_delta: Vector2<f64>,
    /// Window-pixel position where the movement finger touched down.
    pub joystick_origin: Option<Vector2<f64>>,
    /// Window-pixel current position of the movement finger.
    pub joystick_position: Option<Vector2<f64>>,
}

impl Default for TouchGesture {
    fn default() -> Self {
        Self {
            active: false,
            move_vector: Vector2::zero(),
            look_delta: Vector2::zero(),
            joystick_origin: None,
            joystick_position: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use winit::dpi::PhysicalPosition;
    use winit::event::{DeviceId, MouseButton};

    fn touch_event(phase: TouchPhase, location: (f64, f64), id: u64) -> InputEvent {
        InputEvent::Touch {
            device_id: DeviceId::dummy(),
            phase,
            location: PhysicalPosition::new(location.0, location.1),
            id,
            force: Some(winit::event::Force::Normalized(1.0)),
        }
    }

    fn setup_state() -> InputState {
        let mut state = InputState::new();
        state.surface_resize(PhysicalSize::new(1000, 800));
        state
    }

    #[test]
    fn touch_lifecycle() {
        let mut state = setup_state();

        state.handle_event(touch_event(TouchPhase::Started, (200.0, 300.0), 1));
        assert!(state.has_active_touches());
        assert_eq!(state.active_touch_count(), 1);
        assert_eq!(state.touch_position(1), Some(Vector2::new(200.0, 300.0)));
        assert_eq!(state.touch_origin(1), Some(Vector2::new(200.0, 300.0)));
        assert!(
            state
                .button_state_specific(&InputButton::Touch(1), InputId::Touch(DeviceId::dummy()))
                .unwrap()
        );

        state.handle_event(touch_event(TouchPhase::Moved, (230.0, 330.0), 1));
        assert_eq!(state.touch_delta(1), Some(Vector2::new(30.0, 30.0)));
        assert_eq!(state.touch_position(1), Some(Vector2::new(230.0, 330.0)));
        assert_eq!(state.touch_origin(1), Some(Vector2::new(200.0, 300.0)));

        state.handle_event(touch_event(TouchPhase::Ended, (230.0, 330.0), 1));
        assert!(!state.has_active_touches());
        assert_eq!(state.touch_position(1), None);
        assert_eq!(state.touch_origin(1), None);
        assert_eq!(state.touch_delta(1), None);
        assert!(
            !state
                .button_state_specific(&InputButton::Touch(1), InputId::Touch(DeviceId::dummy()))
                .unwrap()
        );
    }

    #[test]
    fn touch_delta_accumulates_across_moves() {
        let mut state = setup_state();
        state.handle_event(touch_event(TouchPhase::Started, (100.0, 100.0), 1));
        state.handle_event(touch_event(TouchPhase::Moved, (120.0, 100.0), 1));
        state.handle_event(touch_event(TouchPhase::Moved, (130.0, 110.0), 1));
        assert_eq!(state.touch_delta(1), Some(Vector2::new(30.0, 10.0)));
    }

    #[test]
    fn reset_deltas_clears_touch_deltas() {
        let mut state = setup_state();
        state.handle_event(touch_event(TouchPhase::Started, (100.0, 100.0), 1));
        state.handle_event(touch_event(TouchPhase::Moved, (130.0, 100.0), 1));
        assert_eq!(state.touch_delta(1), Some(Vector2::new(30.0, 0.0)));

        state.reset_deltas();
        assert_eq!(state.touch_delta(1), None);
        // Positions (touch-down state) survive the delta reset.
        assert!(state.has_active_touches());
    }

    #[test]
    fn touch_gesture_selects_movement_and_look_fingers() {
        let mut state = setup_state();
        // Finger 1: left half (movement)
        state.handle_event(touch_event(TouchPhase::Started, (200.0, 400.0), 1));
        // Finger 2: right half (look)
        state.handle_event(touch_event(TouchPhase::Started, (700.0, 400.0), 2));

        let gesture = state.touch_gesture();
        assert!(gesture.active);
        assert_eq!(gesture.joystick_origin, Some(Vector2::new(200.0, 400.0)));
        assert_eq!(gesture.joystick_position, Some(Vector2::new(200.0, 400.0)));

        // Move movement finger up-right -> forward + strafe right.
        state.handle_event(touch_event(TouchPhase::Moved, (240.0, 370.0), 1));
        // Move look finger right.
        state.handle_event(touch_event(TouchPhase::Moved, (730.0, 400.0), 2));

        let gesture = state.touch_gesture();
        assert!(gesture.move_vector.x > 0.0);
        assert!(gesture.move_vector.y > 0.0);
        assert_eq!(gesture.look_delta, Vector2::new(30.0, 0.0));

        // When both fingers are on the same half, the lowest id wins.
        let mut state = setup_state();
        state.handle_event(touch_event(TouchPhase::Started, (100.0, 300.0), 5));
        state.handle_event(touch_event(TouchPhase::Started, (300.0, 400.0), 3));
        let gesture = state.touch_gesture();
        assert_eq!(gesture.joystick_origin, Some(Vector2::new(300.0, 400.0)));
    }

    #[test]
    fn touch_gesture_no_surface_size_is_inactive() {
        let state = InputState::new();
        let gesture = state.touch_gesture();
        assert!(!gesture.active);
        assert!(gesture.joystick_origin.is_none());
    }

    #[test]
    fn touch_gesture_honors_custom_radius_and_deadzone() {
        let mut state = setup_state();
        state.handle_event(touch_event(TouchPhase::Started, (200.0, 400.0), 1));

        // Full deflection is relative to the configured radius: a 40px push
        // against a 100px radius yields a 0.4 move vector.
        state.handle_event(touch_event(TouchPhase::Moved, (240.0, 400.0), 1));
        let gesture = state.touch_gesture_with_config(100.0, 10.0);
        assert!((gesture.move_vector.x - 0.4).abs() < 1e-9);
        assert_eq!(gesture.move_vector.y, 0.0);

        // Deltas below the dead-zone clamp to zero.
        state.handle_event(touch_event(TouchPhase::Moved, (204.0, 400.0), 1));
        let gesture = state.touch_gesture_with_config(100.0, 10.0);
        assert_eq!(gesture.move_vector.x, 0.0);
    }

    #[test]
    fn seen_touch_detects_touch_device() {
        let mut state = InputState::new();
        assert!(!state.has_seen_touch());
        state.handle_event(touch_event(TouchPhase::Started, (200.0, 400.0), 1));
        assert!(state.has_seen_touch());
        // Remains true after the finger lifts.
        state.handle_event(touch_event(TouchPhase::Ended, (200.0, 400.0), 1));
        assert!(state.has_seen_touch());
    }

    #[test]
    fn last_input_modality_tracks_touch_keyboard_and_gamepad() {
        let mut state = InputState::new();
        assert!(!state.last_input_was_touch());

        state.handle_event(touch_event(TouchPhase::Started, (100.0, 200.0), 1));
        assert!(state.last_input_was_touch());
        let snapshot = state.take_snapshot();
        assert!(snapshot.last_input_was_touch());

        state.handle_event(InputEvent::GamepadButton {
            gamepad_id: 0,
            button: crate::GamepadButton::South,
            pressed: true,
        });
        assert!(!state.last_input_was_touch());

        state.handle_event(touch_event(TouchPhase::Started, (140.0, 220.0), 1));
        assert!(state.last_input_was_touch());
        state.handle_event(InputEvent::GamepadAxis {
            gamepad_id: 0,
            axis: InputAxis::GamepadLeftStick,
            delta: Vector2::new(0.0, 0.0),
        });
        assert!(state.last_input_was_touch());
        state.handle_event(InputEvent::GamepadAxis {
            gamepad_id: 0,
            axis: InputAxis::GamepadLeftStick,
            delta: Vector2::new(0.5, 0.0),
        });
        assert!(!state.last_input_was_touch());

        state.handle_event(touch_event(TouchPhase::Started, (180.0, 240.0), 1));
        assert!(state.last_input_was_touch());
    }

    #[test]
    fn clear_drops_all_game_input_state() {
        let mut state = setup_state();
        let device_id = DeviceId::dummy();
        let kb_mouse = InputId::KeyboardOrMouse(device_id);

        state.handle_event(InputEvent::MouseMovedDelta {
            device_id,
            delta: (5.0, 3.0),
        });
        state.handle_event(InputEvent::MouseButton {
            device_id,
            state: ElementState::Pressed,
            button: MouseButton::Left,
        });
        state.handle_event(touch_event(TouchPhase::Started, (10.0, 10.0), 1));

        assert!(
            state
                .button_state_specific(&InputButton::Mouse(MouseButton::Left), kb_mouse)
                .unwrap()
        );
        assert!(
            state
                .delta_state_specific(&InputAxis::MouseMovement, kb_mouse)
                .is_some()
        );
        assert!(state.touch_position(1).is_some());

        state.clear();

        assert!(
            state
                .button_state_specific(&InputButton::Mouse(MouseButton::Left), kb_mouse)
                .is_none()
        );
        assert!(
            state
                .delta_state_specific(&InputAxis::MouseMovement, kb_mouse)
                .is_none()
        );
        assert_eq!(state.touch_position(1), None);
        assert!(state.has_seen_touch(), "platform capability stays known");
    }

    #[test]
    fn gamepad_axis_components_do_not_clobber_each_other() {
        let mut state = setup_state();
        // Android repeats every axis each frame. A centered Y must not erase
        // a deflected X on the same stick.
        state.handle_event(InputEvent::GamepadAxisValue {
            gamepad_id: 0,
            axis: InputAxis::GamepadRightStick,
            component: GamepadAxisComponent::X,
            value: 1.0,
        });
        state.handle_event(InputEvent::GamepadAxisValue {
            gamepad_id: 0,
            axis: InputAxis::GamepadRightStick,
            component: GamepadAxisComponent::Y,
            value: 0.0,
        });
        let (_, stick) = state
            .delta_state_any(&InputAxis::GamepadRightStick)
            .expect("right stick state");
        assert_eq!(stick, Vector2::new(0.0, 1.0));

        // Releasing X clears only X and preserves a later Y deflection.
        state.handle_event(InputEvent::GamepadAxisValue {
            gamepad_id: 0,
            axis: InputAxis::GamepadRightStick,
            component: GamepadAxisComponent::Y,
            value: -0.5,
        });
        state.handle_event(InputEvent::GamepadAxisValue {
            gamepad_id: 0,
            axis: InputAxis::GamepadRightStick,
            component: GamepadAxisComponent::X,
            value: 0.0,
        });
        let (_, stick) = state
            .delta_state_any(&InputAxis::GamepadRightStick)
            .expect("right stick state");
        assert_eq!(stick, Vector2::new(-0.5, 0.0));
    }

    #[test]
    fn gamepad_stick_deadzone_filters_resting_drift() {
        let mut state = setup_state();
        for (component, value) in [
            (GamepadAxisComponent::X, 0.02),
            (GamepadAxisComponent::Y, -0.03),
        ] {
            state.handle_event(InputEvent::GamepadAxisValue {
                gamepad_id: 0,
                axis: InputAxis::GamepadRightStick,
                component,
                value,
            });
        }
        let (_, stick) = state
            .delta_state_any(&InputAxis::GamepadRightStick)
            .expect("right stick state");
        assert!(stick.is_zero(), "resting drift leaked through: {stick:?}");

        state.handle_event(InputEvent::GamepadAxisValue {
            gamepad_id: 0,
            axis: InputAxis::GamepadRightStick,
            component: GamepadAxisComponent::Y,
            value: 0.5,
        });
        let (_, stick) = state
            .delta_state_any(&InputAxis::GamepadRightStick)
            .expect("right stick state");
        assert_eq!(stick, Vector2::new(0.5, 0.0));
    }

    #[test]
    fn take_snapshot_moves_axis_deltas_and_clones_buttons() {
        let mut state = setup_state();
        let device_id = DeviceId::dummy();
        let kb_mouse = InputId::KeyboardOrMouse(device_id);
        state.handle_event(InputEvent::MouseMovedDelta {
            device_id,
            delta: (5.0, 3.0),
        });
        state.handle_event(InputEvent::MouseButton {
            device_id,
            state: ElementState::Pressed,
            button: MouseButton::Left,
        });
        let before = state.delta_state_specific(&InputAxis::MouseMovement, kb_mouse);
        assert!(before.is_some());

        let snapshot = state.take_snapshot();

        // The axis delta is *moved* into the snapshot…
        assert_eq!(
            snapshot.delta_state_specific(&InputAxis::MouseMovement, kb_mouse),
            before
        );
        // …so the live state no longer carries it and cannot read it stale next frame.
        assert!(
            state
                .delta_state_specific(&InputAxis::MouseMovement, kb_mouse)
                .is_none()
        );
        // Button states persist (cloned, not moved) for the next frame.
        let left = InputButton::Mouse(MouseButton::Left);
        assert!(state.button_state_specific(&left, kb_mouse).unwrap());
        assert!(snapshot.button_state_specific(&left, kb_mouse).unwrap());
    }

    #[test]
    fn take_snapshot_keeps_held_gamepad_axes_live() {
        let mut state = setup_state();
        state.handle_event(InputEvent::GamepadAxisValue {
            gamepad_id: 0,
            axis: InputAxis::GamepadLeftStick,
            component: GamepadAxisComponent::X,
            value: 0.75,
        });

        let expected = Vector2::new(0.0, 0.75);
        let first = state.take_snapshot();
        assert_eq!(
            first
                .delta_state_any(&InputAxis::GamepadLeftStick)
                .expect("first snapshot axis")
                .1,
            expected
        );

        // No new gamepad event arrived, but the stick is still held.
        let second = state.take_snapshot();
        assert_eq!(
            second
                .delta_state_any(&InputAxis::GamepadLeftStick)
                .expect("second snapshot axis")
                .1,
            expected
        );
    }

    #[test]
    fn take_snapshot_preserves_touch_state() {
        let mut state = setup_state();
        state.handle_event(touch_event(TouchPhase::Started, (200.0, 400.0), 1));
        state.handle_event(touch_event(TouchPhase::Moved, (230.0, 430.0), 1));
        state.handle_event(touch_event(TouchPhase::Started, (700.0, 400.0), 2));
        state.handle_event(touch_event(TouchPhase::Moved, (730.0, 400.0), 2));
        assert!(state.touch_delta(1).is_some());
        assert!(state.touch_delta(2).is_some());

        let before = state.touch_gesture();
        let snapshot = state.take_snapshot();

        // Touch gesture state must survive into the snapshot — the camera
        // controller and the on-screen joystick both read it from InputSnapshot.
        assert!(snapshot.has_active_touches());
        assert!(snapshot.has_seen_touch());
        assert_eq!(snapshot.active_touch_count(), 2);
        assert_eq!(snapshot.touch_position(1), Some(Vector2::new(230.0, 430.0)));
        assert_eq!(snapshot.touch_origin(1), Some(Vector2::new(200.0, 400.0)));

        // The whole gesture resolves identically — the 30px diagonal drag of
        // the left-half finger is a real joystick deflection, and the 30px
        // right-half drag is the look delta.
        let gesture = snapshot.touch_gesture();
        assert!(gesture.active);
        assert_eq!(gesture.joystick_origin, before.joystick_origin);
        assert_eq!(gesture.joystick_position, before.joystick_position);
        assert_eq!(gesture.move_vector, before.move_vector);
        assert_eq!(gesture.move_vector, Vector2::new(3.0 / 7.0, -3.0 / 7.0));
        assert_eq!(gesture.look_delta, Vector2::new(30.0, 0.0));

        // Per-frame touch deltas are moved, so the live state starts clean…
        assert!(state.touch_delta(1).is_none());
        assert!(state.touch_delta(2).is_none());
        // …but the persistent touch positions/origins survive for the next frame.
        assert!(state.has_active_touches());
        assert_eq!(state.touch_position(1), Some(Vector2::new(230.0, 430.0)));
        assert_eq!(state.touch_position(2), Some(Vector2::new(730.0, 400.0)));
    }

    #[test]
    fn take_snapshot_preserves_cursor_and_surface_size() {
        let mut state = setup_state();
        let device_id = DeviceId::dummy();
        state.handle_event(InputEvent::MouseMovedPosition {
            device_id,
            position: PhysicalPosition::new(123.0, 456.0),
        });

        let snapshot = state.take_snapshot();

        assert_eq!(
            snapshot.mouse_cursor_position_state(),
            state.mouse_cursor_position_state()
        );
        assert_eq!(snapshot.surface_size(), state.surface_size());
    }
}
