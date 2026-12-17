use winit::{event::MouseButton, keyboard::PhysicalKey};

/// A gamepad button in semantic (SDL-style) form.
///
/// Mirrors the gilrs/SDL button set so every backend speaks one
/// vocabulary: gilrs reports these on desktop, and mobile platform
/// providers (Android `KEYCODE_BUTTON_*`, iOS `GCController`) translate
/// into them at the event boundary.
///
/// The `#[repr(u32)]` discriminants are the engine's device-event ABI:
/// mobile backends report buttons as these codes through
/// `winit::event::DeviceEvent::Button`.
#[cfg(feature = "gamepad_input")]
#[derive(Debug, PartialEq, Eq, Hash, Clone, Copy, Default)]
#[repr(u32)]
pub enum GamepadButton {
    /// Bottom face action button (cross/A).
    South = 0,
    /// Right face action button (circle/B).
    East = 1,
    /// Top face action button (triangle/Y).
    North = 2,
    /// Left face action button (square/X).
    West = 3,
    /// Auxiliary face button C.
    C = 4,
    /// Auxiliary face button Z.
    Z = 5,
    /// Primary left trigger/bumper.
    LeftTrigger = 6,
    /// Secondary left trigger/bumper.
    LeftTrigger2 = 7,
    /// Primary right trigger/bumper.
    RightTrigger = 8,
    /// Secondary right trigger/bumper.
    RightTrigger2 = 9,
    /// Select/Back/View button.
    Select = 10,
    /// Start/Menu button.
    Start = 11,
    /// Guide/Home/Mode button.
    Mode = 12,
    /// Press of the left stick.
    LeftThumb = 13,
    /// Press of the right stick.
    RightThumb = 14,
    /// D-pad up.
    DPadUp = 15,
    /// D-pad down.
    DPadDown = 16,
    /// D-pad left.
    DPadLeft = 17,
    /// D-pad right.
    DPadRight = 18,
    /// Unrecognized button reported by a backend.
    #[default]
    Unknown = 19,
}

#[cfg(feature = "gamepad_input")]
impl GamepadButton {
    /// Decode a device-event ABI button code. `None` for unknown codes.
    pub fn from_abi(code: u32) -> Option<Self> {
        Some(match code {
            0 => Self::South,
            1 => Self::East,
            2 => Self::North,
            3 => Self::West,
            4 => Self::C,
            5 => Self::Z,
            6 => Self::LeftTrigger,
            7 => Self::LeftTrigger2,
            8 => Self::RightTrigger,
            9 => Self::RightTrigger2,
            10 => Self::Select,
            11 => Self::Start,
            12 => Self::Mode,
            13 => Self::LeftThumb,
            14 => Self::RightThumb,
            15 => Self::DPadUp,
            16 => Self::DPadDown,
            17 => Self::DPadLeft,
            18 => Self::DPadRight,
            19 => Self::Unknown,
            _ => return None,
        })
    }

    /// Whether this is one of the face action buttons (`South` through `Z`).
    pub fn is_action(self) -> bool {
        use GamepadButton::*;
        matches!(self, South | East | North | West | C | Z)
    }

    /// Whether this is a trigger or shoulder button.
    pub fn is_trigger(self) -> bool {
        use GamepadButton::*;
        matches!(
            self,
            LeftTrigger | LeftTrigger2 | RightTrigger | RightTrigger2
        )
    }

    /// Whether this is a menu button (`Select`, `Start`, or `Mode`).
    pub fn is_menu(self) -> bool {
        use GamepadButton::*;
        matches!(self, Select | Start | Mode)
    }

    /// Whether this is a thumbstick click.
    pub fn is_stick(self) -> bool {
        use GamepadButton::*;
        matches!(self, LeftThumb | RightThumb)
    }

    /// Whether this is a D-pad direction.
    pub fn is_dpad(self) -> bool {
        use GamepadButton::*;
        matches!(self, DPadUp | DPadDown | DPadLeft | DPadRight)
    }
}

/// A discrete input source whose pressed state can be queried from
/// [`InputState`](crate::InputState).
#[derive(Debug, PartialEq, Eq, Hash, Clone, Copy)]
pub enum InputButton {
    /// A physical keyboard key.
    Keyboard(PhysicalKey),
    /// A mouse button.
    Mouse(MouseButton),
    /// A finger touching the screen, identified by its winit touch id.
    Touch(u64),
    /// A semantic gamepad button.
    #[cfg(feature = "gamepad_input")]
    Gamepad(GamepadButton),
}
