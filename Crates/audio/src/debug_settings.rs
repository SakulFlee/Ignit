//! Settings for the audio debug overlay.
//!
//! Kept in the always-compiled foundation so the debug UI can expose the
//! overlay toggles even when the Kira backend feature is disabled.

/// Which audio debug categories to draw.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AudioDebugSettings {
    /// Master switch. Toggle it from the quick settings menu or the debug UI.
    pub enabled: bool,
    /// Draw the listener position and forward/up axes.
    pub listener: bool,
    /// Draw emitter spheres and their listener lines.
    pub emitters: bool,
    /// Draw the min/max distance rings around spatial emitters.
    pub distances: bool,
    /// Draw the zone boundaries.
    pub zones: bool,
    /// Axis length in metres.
    pub axis_length: f32,
    /// Emitter sphere radius in metres.
    pub emitter_radius: f32,
}

impl Default for AudioDebugSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            listener: true,
            emitters: true,
            distances: true,
            zones: true,
            axis_length: 0.6,
            emitter_radius: 0.25,
        }
    }
}
