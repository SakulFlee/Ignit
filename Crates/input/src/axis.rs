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

/// Which component of a two-axis gamepad control reported a value.
///
/// Carried explicitly by [`crate::InputEvent::GamepadAxisValue`] so a centered
/// component (value `0`) can be distinguished from the other component of the
/// same stick or trigger pair.
#[cfg(feature = "gamepad_input")]
#[derive(Debug, PartialEq, Eq, Hash, Clone, Copy)]
pub enum GamepadAxisComponent {
    /// Horizontal component of the stick or trigger pair.
    X,
    /// Vertical component of the stick or trigger pair.
    Y,
}
