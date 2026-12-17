use std::sync::{Arc, Mutex};

use crate::AppContext;

/// Lifecycle state of the application runtime.
///
/// The runtime moves from creation through a ready event loop and an optional
/// suspended state, then into shutdown.
///
/// # Example
///
/// ```
/// use ignit_app::AppState;
///
/// let state = AppState::Starting;
/// assert!(matches!(state, AppState::Starting));
/// ```
#[derive(Debug)]
pub enum AppState {
    /// The runtime has been constructed but the window and GPU context are not
    /// ready yet.
    Starting,
    /// The event loop is active and the shared window/GPU context is available.
    Ready(Arc<Mutex<AppContext>>),
    /// The app was backgrounded (activity paused) but the native window /
    /// context is kept alive so it can be resumed without recreating the
    /// window (mirrors Bevy, which reuses the winit Window across suspend).
    Paused(Arc<Mutex<AppContext>>),
    /// The runtime is shutting down and will not redraw again.
    Ending,
}
