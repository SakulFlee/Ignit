use winit::event::DeviceId;

/// Identifies the device that produced an input state entry.
#[derive(Debug, PartialEq, Eq, Hash, Clone, Copy)]
pub enum InputId {
    /// A keyboard and mouse device pair.
    KeyboardOrMouse(DeviceId),
    /// Touch input (finger/pen on a touchscreen).
    Touch(DeviceId),
    /// A gamepad, identified by a backend-assigned number: gilrs'
    /// `GamepadId` index on desktop, a platform device id (0 for the
    /// single multiplexed pad) on mobile.
    #[cfg(feature = "gamepad_input")]
    Gamepad(u32),
}
