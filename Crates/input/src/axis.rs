#[derive(Debug, PartialEq, Eq, Hash, Clone, Copy)]
pub enum InputAxis {
    MouseMovement,
    MouseScrollWheel,
    #[cfg(feature = "gamepad_input")]
    GamepadLeftStick,
    #[cfg(feature = "gamepad_input")]
    GamepadRightStick,
    #[cfg(feature = "gamepad_input")]
    GamepadTrigger,
}

/// Which component of a two-axis gamepad control reported a value.
///
/// Carried explicitly by [`InputEvent::GamepadAxisValue`] so a centered
/// component (value `0`) can be distinguished from the other component of the
/// same stick or trigger pair.
#[cfg(feature = "gamepad_input")]
#[derive(Debug, PartialEq, Eq, Hash, Clone, Copy)]
pub enum GamepadAxisComponent {
    X,
    Y,
}
