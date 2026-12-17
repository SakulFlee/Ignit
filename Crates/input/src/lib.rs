//! Keyboard, mouse, touch, and gamepad input state for Ignit.
//!
//! Backends translate window, device, and gilrs events into the
//! backend-independent [`InputEvent`] vocabulary. Feed those events into
//! [`InputState`] each frame to track pressed [`InputButton`]s and accumulated
//! [`InputAxis`] deltas by [`InputId`]; systems read the per-frame state (or a
//! snapshot of it) through accessors such as
//! [`InputState::button_state_any`],
//! [`InputState::delta_state_any`], and
//! [`InputState::touch_gesture`].
//!
//! ```
//! use ignit_input::InputState;
//! use winit::dpi::PhysicalSize;
//!
//! let mut state = InputState::new();
//! state.surface_resize(PhysicalSize::new(800, 600));
//! assert!(state.surface_size().is_some());
//! ```
#![warn(missing_docs)]

mod event;
pub use event::*;

mod state;
pub use state::*;

mod id;
pub use id::*;

mod button;
pub use button::*;

mod axis;
pub use axis::*;
