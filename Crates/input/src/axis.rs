/// A continuous input axis tracked by [`InputState`](crate::InputState).
#[derive(Debug, PartialEq, Eq, Hash, Clone, Copy)]
pub enum InputAxis {
    /// Relative mouse movement.
    MouseMovement,
    /// Mouse wheel scroll.
    MouseScrollWheel,
    /// Left gamepad stick as a 2D vector.
    #[cfg(feature = "gamepad_input")]
    GamepadLeftStick,
    /// Right gamepad stick as a 2D vector.
    #[cfg(feature = "gamepad_input")]
    GamepadRightStick,
    /// Gamepad trigger axes.
    #[cfg(feature = "gamepad_input")]
    GamepadTrigger,
}
