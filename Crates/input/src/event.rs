use std::fmt::Debug;

#[cfg(feature = "gamepad_input")]
use cgmath::Vector2;
#[cfg(feature = "gamepad_gilrs")]
use gilrs::{Axis, Button, EventType};
use winit::{
    dpi::PhysicalPosition,
    event::{
        DeviceEvent, DeviceId, ElementState, Force, KeyEvent, MouseButton, MouseScrollDelta,
        TouchPhase,
    },
};

#[cfg(feature = "gamepad_input")]
use crate::GamepadAxisComponent;
#[cfg(feature = "gamepad_input")]
use crate::GamepadButton;
#[cfg(feature = "gamepad_input")]
use crate::InputAxis;

/// Device-event axis codes shared with our winit fork's mobile joystick
/// translation — the engine's device-event ABI for
/// `winit::event::DeviceEvent::Motion`.
#[cfg(all(
    any(target_os = "android", target_os = "ios"),
    feature = "gamepad_input"
))]
const MOTION_AXIS_LEFT_STICK_X: u32 = 0;
#[cfg(all(
    any(target_os = "android", target_os = "ios"),
    feature = "gamepad_input"
))]
const MOTION_AXIS_LEFT_STICK_Y: u32 = 1;
#[cfg(all(
    any(target_os = "android", target_os = "ios"),
    feature = "gamepad_input"
))]
const MOTION_AXIS_RIGHT_STICK_X: u32 = 2;
#[cfg(all(
    any(target_os = "android", target_os = "ios"),
    feature = "gamepad_input"
))]
const MOTION_AXIS_RIGHT_STICK_Y: u32 = 3;
#[cfg(all(
    any(target_os = "android", target_os = "ios"),
    feature = "gamepad_input"
))]
const MOTION_AXIS_TRIGGER_LEFT: u32 = 4;
#[cfg(all(
    any(target_os = "android", target_os = "ios"),
    feature = "gamepad_input"
))]
const MOTION_AXIS_TRIGGER_RIGHT: u32 = 5;

/// A mix of [winit::event::WindowEvent], [winit::event::DeviceEvent] and
/// `gilrs::Event` (with the `gamepad_gilrs` feature) to be used by App
/// implementations. Gamepad variants carry the engine's semantic types —
/// backends translate into this vocabulary at the event boundary.
#[derive(Debug, PartialEq)]
pub enum InputEvent {
    /// A keyboard key was pressed or released.
    KeyboardButton {
        /// Device that emitted the key event.
        device_id: DeviceId,
        /// Winit key event including physical key and press state.
        event: KeyEvent,
        /// Whether the event was synthesized by the platform.
        is_synthetic: bool,
    },
    /// A mouse button was pressed or released.
    MouseButton {
        /// Device that emitted the button event.
        device_id: DeviceId,
        /// Pressed or released.
        state: ElementState,
        /// Which mouse button changed.
        button: MouseButton,
    },
    /// A mouse wheel scroll occurred.
    MouseWheel {
        /// Device that emitted the wheel event.
        device_id: DeviceId,
        /// Scroll amount in lines or physical pixels.
        delta: MouseScrollDelta,
        /// Touch-style phase of the scroll gesture.
        phase: TouchPhase,
    },
    /// The mouse cursor moved to an absolute window position.
    MouseMovedPosition {
        /// Device that emitted the position event.
        device_id: DeviceId,
        /// Absolute cursor position in physical window pixels.
        position: PhysicalPosition<f64>,
    },
    /// Relative mouse movement was reported.
    MouseMovedDelta {
        /// Device that emitted the motion event.
        device_id: DeviceId,
        /// Raw relative `(x, y)` delta.
        delta: (f64, f64),
    },
    /// A touch finger started, moved, or ended.
    Touch {
        /// Device that emitted the touch event.
        device_id: DeviceId,
        /// Touch lifecycle phase.
        phase: TouchPhase,
        /// Absolute finger position in physical window pixels.
        location: PhysicalPosition<f64>,
        /// Winit touch identifier unique among active fingers.
        id: u64,
        /// Optional normalized or absolute pressure.
        force: Option<Force>,
    },
    /// An input device was connected.
    DeviceConnected {
        /// Device that was connected.
        device_id: DeviceId,
    },
    /// An input device was disconnected.
    DeviceDisconnected {
        /// Device that was disconnected.
        device_id: DeviceId,
    },
    /// A gamepad button changed state.
    #[cfg(feature = "gamepad_input")]
    GamepadButton {
        /// Backend-assigned gamepad id.
        gamepad_id: u32,
        /// Semantic button that changed.
        button: GamepadButton,
        /// Whether the button is now pressed.
        pressed: bool,
    },
    /// A gamepad axis or trigger changed deflection.
    #[cfg(feature = "gamepad_input")]
    GamepadAxis {
        /// Backend-assigned gamepad id.
        gamepad_id: u32,
        /// Semantic axis that changed.
        axis: InputAxis,
        /// Absolute stick/trigger position, shaped as `(x, 0)` / `(0, y)`
        /// per reported component; `InputState` stores it as the current
        /// deflection (unlike mouse deltas, which accumulate per frame).
        ///
        /// Prefer [`InputEvent::GamepadAxisValue`] when reporting a centered
        /// component, since `(0, 0)` cannot identify which component changed.
        delta: Vector2<f64>,
    },
    /// A single component of a gamepad stick or trigger pair reporting its
    /// absolute current value. Unlike [`InputEvent::GamepadAxis`], a `0` value
    /// only clears the reported component and preserves the other one.
    #[cfg(feature = "gamepad_input")]
    GamepadAxisValue {
        /// Backend-assigned gamepad id.
        gamepad_id: u32,
        /// Semantic axis that changed.
        axis: InputAxis,
        /// Component of the two-axis control that changed.
        component: GamepadAxisComponent,
        /// Absolute component value in `-1.0..=1.0`.
        value: f64,
    },
    /// A gamepad was connected.
    #[cfg(feature = "gamepad_input")]
    GamepadConnected {
        /// Backend-assigned gamepad id.
        gamepad_id: u32,
    },
    /// A gamepad was disconnected.
    #[cfg(feature = "gamepad_input")]
    GamepadDisconnected {
        /// Backend-assigned gamepad id.
        gamepad_id: u32,
    },
}

impl InputEvent {
    /// Translates a winit [`DeviceEvent`] into an engine [`InputEvent`].
    ///
    /// Device add/remove and relative mouse motion are always mapped. On
    /// mobile targets with `gamepad_input` enabled, the winit fork's
    /// gamepad device-event ABI is translated into [`InputEvent::GamepadAxis`]
    /// and [`InputEvent::GamepadButton`] events. Other device events return
    /// `None`.
    pub fn convert_device_event(device_id: DeviceId, device_event: DeviceEvent) -> Option<Self> {
        match device_event {
            DeviceEvent::Added => Some(Self::DeviceConnected { device_id }),
            DeviceEvent::Removed => Some(Self::DeviceDisconnected { device_id }),
            DeviceEvent::MouseMotion { delta } => {
                Some(InputEvent::MouseMovedDelta { device_id, delta })
            }
            // Mobile joystick translation (our winit fork): gamepad axes
            // and buttons arrive as generic device events carrying
            // engine-ABI u32 codes. Gated to mobile because desktop
            // backends report mouse-relative data through Motion/Button,
            // which must not be read as gamepad input.
            #[cfg(all(
                any(target_os = "android", target_os = "ios"),
                feature = "gamepad_input"
            ))]
            DeviceEvent::Motion { axis, value } => {
                let (input_axis, component) = match axis {
                    MOTION_AXIS_LEFT_STICK_X => {
                        (InputAxis::GamepadLeftStick, GamepadAxisComponent::X)
                    }
                    MOTION_AXIS_LEFT_STICK_Y => {
                        (InputAxis::GamepadLeftStick, GamepadAxisComponent::Y)
                    }
                    MOTION_AXIS_RIGHT_STICK_X => {
                        (InputAxis::GamepadRightStick, GamepadAxisComponent::X)
                    }
                    MOTION_AXIS_RIGHT_STICK_Y => {
                        (InputAxis::GamepadRightStick, GamepadAxisComponent::Y)
                    }
                    MOTION_AXIS_TRIGGER_LEFT => {
                        (InputAxis::GamepadTrigger, GamepadAxisComponent::X)
                    }
                    MOTION_AXIS_TRIGGER_RIGHT => {
                        (InputAxis::GamepadTrigger, GamepadAxisComponent::Y)
                    }
                    _ => return None,
                };
                // Mobile multiplexes its pads behind a single device id
                // (winit's DeviceId has no stable numeric form), so the
                // first gamepad is id 0.
                Some(Self::GamepadAxisValue {
                    gamepad_id: 0,
                    axis: input_axis,
                    component,
                    value,
                })
            }
            #[cfg(all(
                any(target_os = "android", target_os = "ios"),
                feature = "gamepad_input"
            ))]
            DeviceEvent::Button { button, state } => Some(Self::GamepadButton {
                gamepad_id: 0,
                button: GamepadButton::from_abi(button)?,
                pressed: state == ElementState::Pressed,
            }),
            _ => None,
        }
    }

    /// Translates a gilrs gamepad event into an engine [`InputEvent`].
    ///
    /// Buttons, sticks, triggers, and connection changes are mapped to the
    /// semantic gamepad variants. Axes that are not modeled (such as the
    /// D-pad, which gilrs reports as buttons) return `None`.
    #[cfg(feature = "gamepad_gilrs")]
    pub fn convert_gil_event(gil_event: gilrs::Event) -> Option<Self> {
        let gamepad_id = u32::try_from(usize::from(gil_event.id)).unwrap_or(u32::MAX);
        match gil_event.event {
            EventType::ButtonPressed(button, _) | EventType::ButtonRepeated(button, _) => {
                Some(Self::GamepadButton {
                    gamepad_id,
                    button: convert_gil_button(button),
                    pressed: true,
                })
            }
            EventType::ButtonReleased(button, _) => Some(Self::GamepadButton {
                gamepad_id,
                button: convert_gil_button(button),
                pressed: false,
            }),
            EventType::AxisChanged(axis, value, _) => {
                let (input_axis, component) = match axis {
                    Axis::LeftStickX => (InputAxis::GamepadLeftStick, GamepadAxisComponent::X),
                    Axis::LeftStickY => (InputAxis::GamepadLeftStick, GamepadAxisComponent::Y),
                    Axis::RightStickX => (InputAxis::GamepadRightStick, GamepadAxisComponent::X),
                    Axis::RightStickY => (InputAxis::GamepadRightStick, GamepadAxisComponent::Y),
                    Axis::LeftZ => (InputAxis::GamepadTrigger, GamepadAxisComponent::X),
                    Axis::RightZ => (InputAxis::GamepadTrigger, GamepadAxisComponent::Y),
                    // D-pad axes and unknown axes are not modeled — D-pad
                    // presses arrive as button events instead.
                    _ => return None,
                };
                Some(Self::GamepadAxisValue {
                    gamepad_id,
                    axis: input_axis,
                    component,
                    value: value as f64,
                })
            }
            EventType::Connected => Some(Self::GamepadConnected { gamepad_id }),
            EventType::Disconnected | EventType::Dropped => {
                Some(Self::GamepadDisconnected { gamepad_id })
            }
            _ => None,
        }
    }
}

/// Mechanical 1:1 translation of gilrs' button set into the semantic set.
#[cfg(feature = "gamepad_gilrs")]
fn convert_gil_button(button: Button) -> GamepadButton {
    match button {
        Button::South => GamepadButton::South,
        Button::East => GamepadButton::East,
        Button::North => GamepadButton::North,
        Button::West => GamepadButton::West,
        Button::C => GamepadButton::C,
        Button::Z => GamepadButton::Z,
        Button::LeftTrigger => GamepadButton::LeftTrigger,
        Button::LeftTrigger2 => GamepadButton::LeftTrigger2,
        Button::RightTrigger => GamepadButton::RightTrigger,
        Button::RightTrigger2 => GamepadButton::RightTrigger2,
        Button::Select => GamepadButton::Select,
        Button::Start => GamepadButton::Start,
        Button::Mode => GamepadButton::Mode,
        Button::LeftThumb => GamepadButton::LeftThumb,
        Button::RightThumb => GamepadButton::RightThumb,
        Button::DPadUp => GamepadButton::DPadUp,
        Button::DPadDown => GamepadButton::DPadDown,
        Button::DPadLeft => GamepadButton::DPadLeft,
        Button::DPadRight => GamepadButton::DPadRight,
        Button::Unknown => GamepadButton::Unknown,
    }
}
