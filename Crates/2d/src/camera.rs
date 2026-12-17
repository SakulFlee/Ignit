//! Orthographic and perspective 2D cameras and screen/world conversions.

use cgmath::{
    EuclideanSpace, Matrix4, Point2, Point3, Rad, SquareMatrix, Vector2, Vector3, Vector4,
};
use ignit_math::{ortho_wgpu, perspective_wgpu};

/// A 2D camera that projects world-space coordinates into wgpu clip space.
///
/// World space uses **+Y up** and is independent of the screen's Y-down
/// coordinate system. [`world_to_screen`](Self::world_to_screen) and
/// [`screen_to_world`](Self::screen_to_world) perform the screen-space flip.
///
/// Orthographic `zoom` maps world units to pixels: at `zoom = 1.0`, one world
/// unit is one pixel; at `zoom = 100.0`, one world unit is 100 pixels.
///
/// The projection is rebuilt from the current screen size every frame, so
/// resizing needs no camera state: both axes scale by the same `zoom`, and a
/// non-square viewport simply reveals more world horizontally (or vertically)
/// without stretching geometry. [`visible_world_size`](Self::visible_world_size)
/// reports the resulting extent.
///
/// [`Camera2D::Perspective`] is implemented with the wgpu perspective
/// projection and is usable for 2.5D and isometric views; `screen_to_world`
/// unprojects onto the `z = 0` world plane. The retained 2D scene only writes
/// 2D positions, so it uses the orthographic variant.
#[derive(Debug, Clone)]
pub enum Camera2D {
    /// Standard 2D orthographic projection.
    Orthographic {
        /// Center of the camera view in world space.
        eye: Point2<f32>,
        /// Pixels per world unit.
        zoom: f32,
        /// Distance to the near plane in view space.
        near: f32,
        /// Distance to the far plane in view space.
        far: f32,
    },
    /// Perspective projection for 2.5D or isometric views.
    Perspective {
        /// Camera position in 3D space.
        eye: Point3<f32>,
        /// Vertical field of view.
        fov: Rad<f32>,
        /// Distance to the near plane in view space.
        near: f32,
        /// Distance to the far plane in view space.
        far: f32,
    },
}

impl Default for Camera2D {
    fn default() -> Self {
        Self::Orthographic {
            eye: Point2::origin(),
            zoom: 1.0,
            near: 0.0,
            far: 100.0,
        }
    }
}

impl Camera2D {
    /// Creates a new orthographic camera centered at the origin.
    pub fn orthographic(zoom: f32) -> Self {
        Self::Orthographic {
            eye: Point2::origin(),
            zoom,
            near: 0.0,
            far: 100.0,
        }
    }

    /// Creates a new orthographic camera with a specific center.
    pub fn orthographic_at(eye: Point2<f32>, zoom: f32) -> Self {
        Self::Orthographic {
            eye,
            zoom,
            near: 0.0,
            far: 100.0,
        }
    }

    /// Creates a new perspective camera.
    pub fn perspective(eye: Point3<f32>, fov: Rad<f32>, near: f32, far: f32) -> Self {
        Self::Perspective {
            eye,
            fov,
            near,
            far,
        }
    }

    /// Builds the view-projection matrix for the given screen size.
    ///
    /// The matrix uses the wgpu/WebGPU clip-space convention: `+Y` up and
    /// depth in `0..1`.
    pub fn build_view_projection_matrix(
        &self,
        screen_width: f32,
        screen_height: f32,
    ) -> Matrix4<f32> {
        let width = screen_width.max(1.0);
        let height = screen_height.max(1.0);

        match *self {
            Camera2D::Orthographic {
                eye,
                zoom,
                near,
                far,
            } => {
                let zoom = zoom.max(f32::EPSILON);
                let half_width = width / (2.0 * zoom);
                let half_height = height / (2.0 * zoom);

                let left = eye.x - half_width;
                let right = eye.x + half_width;
                let bottom = eye.y - half_height;
                let top = eye.y + half_height;

                ortho_wgpu(left, right, bottom, top, near, far.max(near + 0.001), false)
            }
            Camera2D::Perspective {
                eye,
                fov,
                near,
                far,
            } => {
                let aspect = width / height;
                let proj = perspective_wgpu(fov, aspect, near, far, false);
                let view = Matrix4::look_at_rh(
                    eye,
                    eye + Vector3::new(0.0, 0.0, -1.0),
                    Vector3::new(0.0, 1.0, 0.0),
                );
                proj * view
            }
        }
    }

    /// Transforms a world-space 2D point to screen-space pixel coordinates.
    pub fn world_to_screen(
        &self,
        world_pos: Point2<f32>,
        screen_width: f32,
        screen_height: f32,
    ) -> Point2<f32> {
        let width = screen_width.max(1.0);
        let height = screen_height.max(1.0);

        match *self {
            Camera2D::Orthographic { eye, zoom, .. } => {
                let zoom = zoom.max(f32::EPSILON);
                Point2::new(
                    (world_pos.x - eye.x) * zoom + width / 2.0,
                    height / 2.0 - (world_pos.y - eye.y) * zoom,
                )
            }
            Camera2D::Perspective { .. } => {
                let clip = self.build_view_projection_matrix(width, height)
                    * Vector4::new(world_pos.x, world_pos.y, 0.0, 1.0);
                if clip.w.abs() < f32::EPSILON {
                    return Point2::new(width / 2.0, height / 2.0);
                }

                let ndc = clip.truncate() / clip.w;
                Point2::new(
                    (ndc.x * 0.5 + 0.5) * width,
                    (1.0 - (ndc.y * 0.5 + 0.5)) * height,
                )
            }
        }
    }

    /// Transforms a screen-space pixel coordinate to world-space 2D point.
    ///
    /// For perspective cameras the result lies on the `z = 0` world plane.
    pub fn screen_to_world(
        &self,
        screen_pos: Point2<f32>,
        screen_width: f32,
        screen_height: f32,
    ) -> Point2<f32> {
        let width = screen_width.max(1.0);
        let height = screen_height.max(1.0);

        match *self {
            Camera2D::Orthographic { eye, zoom, .. } => {
                let zoom = zoom.max(f32::EPSILON);
                Point2::new(
                    (screen_pos.x - width / 2.0) / zoom + eye.x,
                    (height / 2.0 - screen_pos.y) / zoom + eye.y,
                )
            }
            Camera2D::Perspective { .. } => {
                let inv = self.build_view_projection_matrix(width, height).invert();
                let Some(inv) = inv else {
                    return self.eye();
                };

                let ndc_x = screen_pos.x / width * 2.0 - 1.0;
                let ndc_y = 1.0 - screen_pos.y / height * 2.0;
                let unproject = |z: f32| {
                    let point = inv * Vector4::new(ndc_x, ndc_y, z, 1.0);
                    point.truncate() / point.w
                };

                let near = unproject(0.0);
                let far = unproject(1.0);
                let dz = far.z - near.z;
                if dz.abs() < f32::EPSILON {
                    return self.eye();
                }

                let t = -near.z / dz;
                Point2::new(near.x + (far.x - near.x) * t, near.y + (far.y - near.y) * t)
            }
        }
    }

    /// Size of the visible world region for the given screen size, in world
    /// units.
    ///
    /// Orthographic cameras see `screen_size / zoom`; perspective cameras
    /// report the extent of the `z = 0` plane that the viewport covers.
    pub fn visible_world_size(&self, screen_width: f32, screen_height: f32) -> Vector2<f32> {
        let width = screen_width.max(1.0);
        let height = screen_height.max(1.0);

        match *self {
            Camera2D::Orthographic { zoom, .. } => {
                let zoom = zoom.max(f32::EPSILON);
                Vector2::new(width / zoom, height / zoom)
            }
            Camera2D::Perspective { .. } => {
                let min = self.screen_to_world(Point2::new(0.0, 0.0), width, height);
                let max = self.screen_to_world(Point2::new(width, height), width, height);
                Vector2::new((max.x - min.x).abs(), (max.y - min.y).abs())
            }
        }
    }

    /// Returns the eye position (center of view for orthographic cameras).
    pub fn eye(&self) -> Point2<f32> {
        match *self {
            Camera2D::Orthographic { eye, .. } => eye,
            Camera2D::Perspective { eye, .. } => Point2::new(eye.x, eye.y),
        }
    }

    /// Returns the zoom factor (1.0 for perspective cameras).
    pub fn zoom(&self) -> f32 {
        match *self {
            Camera2D::Orthographic { zoom, .. } => zoom,
            Camera2D::Perspective { .. } => 1.0,
        }
    }

    /// Moves the camera by the given offset in world space.
    pub fn translate(&mut self, offset: Vector3<f32>) {
        match self {
            Camera2D::Orthographic { eye, .. } => {
                eye.x += offset.x;
                eye.y += offset.y;
            }
            Camera2D::Perspective { eye, .. } => {
                eye.x += offset.x;
                eye.y += offset.y;
                eye.z += offset.z;
            }
        }
    }

    /// Sets the zoom factor (only affects orthographic cameras).
    pub fn set_zoom(&mut self, zoom: f32) {
        if let Camera2D::Orthographic { zoom: z, .. } = self {
            *z = zoom;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cgmath::InnerSpace;

    fn assert_point_eq(actual: Point2<f32>, expected: Point2<f32>) {
        assert!(
            (actual - expected).magnitude() < 1e-4,
            "expected {expected:?}, got {actual:?}"
        );
    }

    #[test]
    fn orthographic_default() {
        let cam = Camera2D::default();
        assert_eq!(cam.eye(), Point2::origin());
        assert_eq!(cam.zoom(), 1.0);
    }

    #[test]
    fn orthographic_zoom() {
        let cam = Camera2D::orthographic(2.0);
        assert_eq!(cam.zoom(), 2.0);
    }

    #[test]
    fn orthographic_view_projection_centers_the_eye() {
        let cam = Camera2D::orthographic(1.0);
        let mvp = cam.build_view_projection_matrix(100.0, 100.0);

        let center = mvp * Vector4::new(0.0, 0.0, 0.0, 1.0);
        assert!(center.x.abs() < 0.01);
        assert!(center.y.abs() < 0.01);
    }

    #[test]
    fn world_to_screen_uses_y_down_screen_space() {
        let cam = Camera2D::orthographic(1.0);
        let screen = cam.world_to_screen(Point2::new(10.0, 20.0), 100.0, 100.0);
        assert_point_eq(screen, Point2::new(60.0, 30.0));
    }

    #[test]
    fn screen_to_world_inverts_world_to_screen() {
        let cam = Camera2D::orthographic(2.0);
        let world = Point2::new(15.0, 25.0);
        let screen = cam.world_to_screen(world, 800.0, 600.0);
        let back = cam.screen_to_world(screen, 800.0, 600.0);
        assert_point_eq(back, world);
    }

    #[test]
    fn projection_and_world_to_screen_agree() {
        let cam = Camera2D::orthographic_at(Point2::new(-4.0, 2.0), 2.5);
        let world = Point2::new(1.25, -3.5);
        let (width, height) = (800.0, 600.0);

        let clip = cam.build_view_projection_matrix(width, height)
            * Vector4::new(world.x, world.y, 0.0, 1.0);
        let ndc = clip.truncate() / clip.w;
        let projected = Point2::new(
            (ndc.x * 0.5 + 0.5) * width,
            (1.0 - (ndc.y * 0.5 + 0.5)) * height,
        );

        assert_point_eq(cam.world_to_screen(world, width, height), projected);
    }

    #[test]
    fn translate_camera() {
        let mut cam = Camera2D::orthographic(1.0);
        cam.translate(Vector3::new(10.0, 20.0, 0.0));
        assert_eq!(cam.eye(), Point2::new(10.0, 20.0));
    }

    #[test]
    fn set_zoom() {
        let mut cam = Camera2D::orthographic(1.0);
        cam.set_zoom(2.0);
        assert_eq!(cam.zoom(), 2.0);

        // Perspective cameras ignore zoom.
        let mut cam = Camera2D::perspective(
            Point3::new(0.0, 0.0, 5.0),
            Rad(std::f32::consts::FRAC_PI_4),
            0.1,
            100.0,
        );
        cam.set_zoom(2.0);
        assert_eq!(cam.zoom(), 1.0);
    }

    #[test]
    fn perspective_world_screen_roundtrip() {
        let cam = Camera2D::perspective(
            Point3::new(0.0, 0.0, 5.0),
            Rad(std::f32::consts::FRAC_PI_4),
            0.1,
            100.0,
        );
        let world = Point2::new(1.0, -0.5);
        let screen = cam.world_to_screen(world, 800.0, 600.0);
        let back = cam.screen_to_world(screen, 800.0, 600.0);
        assert_point_eq(back, world);
    }

    #[test]
    fn non_square_viewport_keeps_a_uniform_scale() {
        let cam = Camera2D::orthographic(4.0);
        let (width, height) = (1280.0, 720.0);

        let origin = cam.world_to_screen(Point2::new(0.0, 0.0), width, height);
        let right = cam.world_to_screen(Point2::new(1.0, 0.0), width, height);
        let up = cam.world_to_screen(Point2::new(0.0, 1.0), width, height);

        // One world unit is `zoom` pixels on both axes; only the Y sign flips.
        assert!((right.x - origin.x - 4.0).abs() < 1e-4);
        assert!((origin.y - up.y - 4.0).abs() < 1e-4);
    }

    #[test]
    fn visible_world_size_preserves_the_viewport_aspect() {
        let cam = Camera2D::orthographic(4.0);
        let (width, height) = (1280.0, 720.0);
        let size = cam.visible_world_size(width, height);

        assert!((size.y - height / 4.0).abs() < 1e-4);
        assert!((size.x / size.y - width / height).abs() < 1e-4);
    }

    #[test]
    fn visible_world_size_follows_resize() {
        let cam = Camera2D::orthographic(4.0);

        for (width, height) in [(1280.0, 720.0), (720.0, 1280.0), (1920.0, 1080.0)] {
            let size = cam.visible_world_size(width, height);
            assert!((size.x - width / 4.0).abs() < 1e-4);
            assert!((size.y - height / 4.0).abs() < 1e-4);
        }
    }

    #[test]
    fn resize_preserves_world_screen_roundtrip() {
        let cam = Camera2D::orthographic_at(Point2::new(-3.0, 7.0), 2.5);
        let world = Point2::new(1.5, 4.25);

        for (width, height) in [(800.0, 600.0), (600.0, 800.0), (3440.0, 1440.0)] {
            let screen = cam.world_to_screen(world, width, height);
            let back = cam.screen_to_world(screen, width, height);
            assert_point_eq(back, world);
        }
    }

    #[test]
    fn perspective_visible_size_matches_the_aspect_ratio() {
        let cam = Camera2D::perspective(
            Point3::new(0.0, 0.0, 5.0),
            Rad(std::f32::consts::FRAC_PI_4),
            0.1,
            100.0,
        );
        let (width, height) = (800.0, 400.0);
        let size = cam.visible_world_size(width, height);

        assert!(
            (size.x / size.y - width / height).abs() < 1e-3,
            "expected aspect {}, got {}",
            width / height,
            size.x / size.y
        );
    }
}
