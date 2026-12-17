//! Device presets and preview-surface state.

use serde::{Deserialize, Serialize};

/// A logical preview resolution.
///
/// Presets describe the canvas dimensions used by the editor's preview
/// surface; they do not create any GPU resources.
///
/// # Example
///
/// ```
/// use ignit_editor::DevicePreset;
///
/// assert_eq!(DevicePreset::Desktop.next(), DevicePreset::Laptop);
/// assert_eq!(
///     DevicePreset::Custom { width: 800, height: 600 }.size(),
///     (800.0, 600.0)
/// );
/// assert!(DevicePreset::Desktop.label().contains("1920"));
/// ```
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum DevicePreset {
    /// Desktop viewport, 1920×1080 logical pixels.
    #[default]
    Desktop,
    /// Laptop viewport, 1440×900 logical pixels.
    Laptop,
    /// Tablet viewport, 1024×768 logical pixels.
    Tablet,
    /// Phone viewport, 390×844 logical pixels.
    Phone,
    /// Custom logical resolution.
    Custom {
        /// Logical canvas width in pixels.
        width: u32,
        /// Logical canvas height in pixels.
        height: u32,
    },
}

impl DevicePreset {
    /// The built-in presets in cycle order, excluding [`Custom`](Self::Custom).
    pub const ALL: [Self; 4] = [Self::Desktop, Self::Laptop, Self::Tablet, Self::Phone];

    /// Returns a display label such as `"Desktop · 1920×1080"`.
    pub fn label(self) -> String {
        match self {
            Self::Desktop => "Desktop · 1920×1080".to_string(),
            Self::Laptop => "Laptop · 1440×900".to_string(),
            Self::Tablet => "Tablet · 1024×768".to_string(),
            Self::Phone => "Phone · 390×844".to_string(),
            Self::Custom { width, height } => format!("Custom · {width}×{height}"),
        }
    }

    /// Returns the logical `(width, height)` of the preset in pixels.
    pub fn size(self) -> (f32, f32) {
        match self {
            Self::Desktop => (1920.0, 1080.0),
            Self::Laptop => (1440.0, 900.0),
            Self::Tablet => (1024.0, 768.0),
            Self::Phone => (390.0, 844.0),
            Self::Custom { width, height } => (width as f32, height as f32),
        }
    }

    /// Next preset in [`ALL`](Self::ALL), wrapping to Desktop.
    ///
    /// A [`Custom`](Self::Custom) preset wraps directly to Desktop.
    pub fn next(self) -> Self {
        match self {
            Self::Desktop => Self::Laptop,
            Self::Laptop => Self::Tablet,
            Self::Tablet => Self::Phone,
            Self::Phone | Self::Custom { .. } => Self::Desktop,
        }
    }
}

/// Preview canvas state: device preset, zoom, and pan offset.
///
/// Zoom is clamped to the range `0.1..=4.0`. Changing the device preset resets
/// both zoom and pan.
///
/// # Example
///
/// ```
/// use ignit_editor::{DevicePreset, PreviewSurface};
///
/// let mut surface = PreviewSurface::default();
/// assert_eq!(surface.device, DevicePreset::Desktop);
/// assert_eq!(surface.zoom, 1.0);
///
/// surface.set_device(DevicePreset::Phone);
/// assert_eq!(surface.size(), (390.0, 844.0));
/// surface.set_zoom(10.0);
/// assert_eq!(surface.zoom, 4.0);
/// surface.pan_by(10.0, -5.0);
/// surface.reset_view();
/// assert_eq!(surface.pan, [0.0, 0.0]);
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct PreviewSurface {
    /// Selected preview device resolution.
    pub device: DevicePreset,
    /// Zoom factor, clamped to `0.1..=4.0`.
    pub zoom: f32,
    /// Pan offset in preview pixels.
    pub pan: [f32; 2],
}

impl Default for PreviewSurface {
    fn default() -> Self {
        Self {
            device: DevicePreset::Desktop,
            zoom: 1.0,
            pan: [0.0, 0.0],
        }
    }
}

impl PreviewSurface {
    /// Returns the logical `(width, height)` of the current device preset.
    pub fn size(&self) -> (f32, f32) {
        self.device.size()
    }

    /// Selects a device preset and resets zoom and pan to their defaults.
    pub fn set_device(&mut self, device: DevicePreset) {
        self.device = device;
        self.zoom = 1.0;
        self.pan = [0.0, 0.0];
    }

    /// Zooms in by 25%, clamped to the maximum of `4.0`.
    pub fn zoom_in(&mut self) {
        self.zoom = (self.zoom * 1.25).clamp(0.1, 4.0);
    }

    /// Zooms out by 25%, clamped to the minimum of `0.1`.
    pub fn zoom_out(&mut self) {
        self.zoom = (self.zoom / 1.25).clamp(0.1, 4.0);
    }

    /// Resets zoom to `1.0` and pan to `[0.0, 0.0]` without changing the device.
    pub fn reset_view(&mut self) {
        self.zoom = 1.0;
        self.pan = [0.0, 0.0];
    }

    /// Sets the zoom factor directly, clamping it to `0.1..=4.0`.
    pub fn set_zoom(&mut self, zoom: f32) {
        self.zoom = zoom.clamp(0.1, 4.0);
    }

    /// Offsets the pan position by `(dx, dy)` preview pixels.
    pub fn pan_by(&mut self, dx: f32, dy: f32) {
        self.pan[0] += dx;
        self.pan[1] += dy;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_cycle_and_report_sizes() {
        assert_eq!(DevicePreset::Desktop.next(), DevicePreset::Laptop);
        assert_eq!(DevicePreset::Phone.next(), DevicePreset::Desktop);
        assert_eq!(DevicePreset::Phone.size(), (390.0, 844.0));
    }

    #[test]
    fn zoom_is_clamped() {
        let mut preview = PreviewSurface::default();
        for _ in 0..100 {
            preview.zoom_in();
        }
        assert_eq!(preview.zoom, 4.0);
        for _ in 0..100 {
            preview.zoom_out();
        }
        assert_eq!(preview.zoom, 0.1);
    }

    #[test]
    fn switching_presets_resets_the_view() {
        let mut preview = PreviewSurface {
            zoom: 3.0,
            pan: [10.0, 20.0],
            ..Default::default()
        };
        preview.set_device(DevicePreset::Tablet);
        assert_eq!(preview.zoom, 1.0);
        assert_eq!(preview.pan, [0.0, 0.0]);
    }
}
