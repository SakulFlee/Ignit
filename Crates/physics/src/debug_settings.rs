//! Settings for the optional 2D and 3D physics debug overlays.
//!
//! The backends own the rendering, but the settings live in the foundation
//! crate so the debug UI can expose overlay toggles without depending on
//! Rapier.

/// Per-category switches and sizes for the 2D physics debug overlay.
///
/// Sizes are mixed on purpose: widths and contact crosses are in screen
/// pixels so they stay readable at any zoom, while axes and contact normals
/// are in metres so they describe world-space quantities.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PhysicsDebugSettings2D {
    /// Master switch. Toggle it from the quick settings menu or the debug UI.
    pub enabled: bool,
    /// Draw collider outlines.
    pub colliders: bool,
    /// Draw each body's local X and Y axes.
    pub axes: bool,
    /// Draw narrow-phase contact points and normals.
    pub contacts: bool,
    /// Include sensor colliders in the outlines.
    pub sensors: bool,
    /// Line width in screen pixels.
    pub line_width: f32,
    /// Length of each body axis in metres.
    pub axis_length: f32,
    /// Half-extent of the contact cross in screen pixels.
    pub contact_size: f32,
    /// Length of the contact-normal line in metres.
    pub contact_normal_length: f32,
}

impl Default for PhysicsDebugSettings2D {
    fn default() -> Self {
        Self {
            enabled: false,
            colliders: true,
            axes: false,
            contacts: true,
            sensors: true,
            line_width: 1.5,
            axis_length: 0.5,
            contact_size: 4.0,
            contact_normal_length: 0.3,
        }
    }
}

/// Which debug categories to draw for the 3D physics debug overlay.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PhysicsDebugSettings3D {
    /// Master switch. Toggle it from the quick settings menu or the debug UI.
    pub enabled: bool,
    /// Collider wireframes.
    pub colliders: bool,
    /// Body axes.
    pub axes: bool,
    /// Narrow-phase contact points.
    pub contacts: bool,
    /// Sensors (usually triggers).
    pub sensors: bool,
    /// Axis and normal lengths in metres.
    pub axis_length: f32,
    /// Contact cross size in metres.
    pub contact_size: f32,
}

impl Default for PhysicsDebugSettings3D {
    fn default() -> Self {
        Self {
            enabled: false,
            colliders: true,
            axes: false,
            contacts: true,
            sensors: true,
            axis_length: 0.5,
            contact_size: 0.06,
        }
    }
}
