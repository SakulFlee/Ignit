//! Device presets and preview-surface state.

use serde::{Deserialize, Serialize};

/// A logical preview resolution.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum DevicePreset {
    #[default]
    Desktop,
    Laptop,
    Tablet,
    Phone,
    Custom {
        width: u32,
        height: u32,
    },
}

impl DevicePreset {
    pub const ALL: [Self; 4] = [Self::Desktop, Self::Laptop, Self::Tablet, Self::Phone];

    pub fn label(self) -> String {
        match self {
            Self::Desktop => "Desktop · 1920×1080".to_string(),
            Self::Laptop => "Laptop · 1440×900".to_string(),
            Self::Tablet => "Tablet · 1024×768".to_string(),
            Self::Phone => "Phone · 390×844".to_string(),
            Self::Custom { width, height } => format!("Custom · {width}×{height}"),
        }
    }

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
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct PreviewSurface {
    pub device: DevicePreset,
    pub zoom: f32,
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
    pub fn size(&self) -> (f32, f32) {
        self.device.size()
    }

    pub fn set_device(&mut self, device: DevicePreset) {
        self.device = device;
        self.zoom = 1.0;
        self.pan = [0.0, 0.0];
    }

    pub fn zoom_in(&mut self) {
        self.zoom = (self.zoom * 1.25).clamp(0.1, 4.0);
    }

    pub fn zoom_out(&mut self) {
        self.zoom = (self.zoom / 1.25).clamp(0.1, 4.0);
    }

    pub fn reset_view(&mut self) {
        self.zoom = 1.0;
        self.pan = [0.0, 0.0];
    }

    pub fn set_zoom(&mut self, zoom: f32) {
        self.zoom = zoom.clamp(0.1, 4.0);
    }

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
