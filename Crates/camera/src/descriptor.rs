//! Camera descriptor — the data that defines a camera in the scene.
//!
//! `CameraDescriptor` implements `ignit_ecs::Component` via the blanket
//! impl (`Debug + Clone + Send + Sync`), so it can be attached to an
//! entity in the ECS world and queried by ECS systems.
//!
//! The renderer reads the active camera via the [`ActiveCamera`] resource
//! (see `ignit_ecs_bridge::resources`).

use std::f32::consts::FRAC_PI_2;

use super::{CameraProjection, CameraTransform, Mode, ProjectionMode};
use cgmath::{InnerSpace, Point3, Vector3};

/// Data describing a camera's placement, projection, and rendering settings.
#[derive(Debug, Clone, PartialEq)]
pub struct CameraDescriptor {
    /// Camera name used in diagnostics and editor panels.
    pub label: String,
    /// World-space eye position.
    pub position: Point3<f32>,
    /// Yaw around the Y axis, in radians.
    pub yaw: f32,
    /// Pitch around the horizontal axis, in radians.
    pub pitch: f32,
    /// Roll around the view axis, in radians.
    pub roll: f32,
    /// Width divided by height.
    pub aspect: f32,
    /// Vertical field of view in degrees for perspective cameras.
    pub fovy: f32,
    /// Perspective by default. Orthographic cameras use `aspect` and
    /// `ortho_height`; `fovy` is ignored.
    pub projection_mode: ProjectionMode,
    /// Vertical view height in world units for orthographic cameras.
    pub ortho_height: f32,
    /// Near clip plane distance in view space.
    pub near: f32,
    /// Far clip plane distance in view space.
    pub far: f32,
    /// Global gamma used by the renderer's tone mapping.
    pub global_gamma: f32,
}

impl CameraDescriptor {
    /// Default camera label.
    pub const DEFAULT_NAME: &'static str = "Default";
    /// Pitch clamp used by [`apply_change`](Self::apply_change), just under
    /// ±90° to avoid gimbal lock.
    pub const SAFE_FRAC_PI_2: f32 = FRAC_PI_2 - 0.0001;
    /// Default [`global_gamma`](Self::global_gamma) value.
    pub const DEFAULT_GAMMA: f32 = 2.2;

    /// Maps [`projection_mode`](Self::projection_mode) and its parameters to a
    /// [`CameraProjection`].
    pub fn projection(&self) -> CameraProjection {
        match self.projection_mode {
            ProjectionMode::Perspective => CameraProjection::Perspective {
                fovy: self.fovy,
                aspect: self.aspect,
            },
            ProjectionMode::Orthographic => CameraProjection::Orthographic {
                height: self.ortho_height,
                aspect: self.aspect,
            },
        }
    }

    /// Applies a [`CameraTransform`] to the camera's position and Euler angles.
    ///
    /// Pitch is clamped to [`SAFE_FRAC_PI_2`](Self::SAFE_FRAC_PI_2). Offset
    /// modes that are view-aligned convert their input using the camera's
    /// current yaw/pitch.
    pub fn apply_change(&mut self, change: CameraTransform) {
        if let Some(mode) = change.pitch {
            match mode {
                Mode::Overwrite(pitch) => self.pitch = pitch,
                Mode::Offset(pitch)
                | Mode::OffsetViewAligned(pitch)
                | Mode::OffsetViewAlignedWithY(pitch) => self.pitch += pitch,
            }

            self.pitch = self
                .pitch
                .clamp(-Self::SAFE_FRAC_PI_2, Self::SAFE_FRAC_PI_2);
        }

        if let Some(mode) = change.yaw {
            match mode {
                Mode::Overwrite(yaw) => self.yaw = yaw,
                Mode::Offset(yaw)
                | Mode::OffsetViewAligned(yaw)
                | Mode::OffsetViewAlignedWithY(yaw) => self.yaw += yaw,
            }
        }

        if let Some(mode) = change.roll {
            match mode {
                Mode::Overwrite(roll) => self.roll = roll,
                Mode::Offset(roll)
                | Mode::OffsetViewAligned(roll)
                | Mode::OffsetViewAlignedWithY(roll) => self.roll += roll,
            }
        }

        if let Some(mode) = change.position {
            match mode {
                Mode::Overwrite(position) => {
                    self.position = Point3 {
                        x: position.x,
                        y: position.y,
                        z: position.z,
                    };
                }
                Mode::Offset(position) => {
                    self.position += position;
                }
                Mode::OffsetViewAligned(position) => {
                    let (yaw_sin, yaw_cos) = self.yaw.sin_cos();

                    // Find alignment unit vectors
                    let unit_forward = Vector3::new(yaw_cos, 0.0, yaw_sin).normalize();
                    let unit_right = Vector3::new(-yaw_sin, 0.0, yaw_cos).normalize();

                    // Apply offsets
                    self.position += unit_forward * position.x;
                    self.position += unit_right * position.z;
                    self.position.y += position.y;
                }
                Mode::OffsetViewAlignedWithY(position) => {
                    let (yaw_sin, yaw_cos) = self.yaw.sin_cos();
                    let (pitch_sin, pitch_cos) = self.pitch.sin_cos();

                    // Find alignment unit vectors
                    let unit_forward =
                        Vector3::new(yaw_cos * pitch_cos, pitch_sin, yaw_sin * pitch_cos)
                            .normalize();
                    let unit_right = Vector3::new(-yaw_sin, 0.0, yaw_cos).normalize();
                    let unit_up = unit_right.cross(unit_forward).normalize();

                    // Apply offsets
                    self.position += unit_forward * position.x;
                    self.position += unit_right * position.z;
                    self.position += unit_up * position.y;
                }
            }
        }
    }
}

impl Default for CameraDescriptor {
    fn default() -> Self {
        Self {
            label: Self::DEFAULT_NAME.into(),
            position: Point3::new(0.0, 0.0, 0.0),
            yaw: 0f32,
            pitch: 0f32,
            roll: 0f32,
            aspect: 16.0 / 9.0,
            fovy: 45.0,
            projection_mode: ProjectionMode::Perspective,
            ortho_height: 10.0,
            near: 0.1,
            far: 10000.0,
            global_gamma: Self::DEFAULT_GAMMA,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn descriptor_maps_projection_mode_to_parameters() {
        let mut descriptor = CameraDescriptor::default();
        assert_eq!(
            descriptor.projection(),
            CameraProjection::Perspective {
                fovy: 45.0,
                aspect: 16.0 / 9.0
            }
        );

        descriptor.projection_mode = ProjectionMode::Orthographic;
        descriptor.ortho_height = 12.0;
        assert_eq!(
            descriptor.projection(),
            CameraProjection::Orthographic {
                height: 12.0,
                aspect: 16.0 / 9.0
            }
        );
    }
}
