//! Axis-aligned clip rectangles for world-2D batches.
//!
//! A clip rectangle is expressed in world units. Scene extraction intersects
//! per-shape clips with the active camera so the renderer can translate the
//! result into a scissor rectangle. Keeping the type in `ignit_2d` means the
//! batch and the renderer share the same geometry without depending on a
//! particular windowing layer.

use cgmath::{Point2, Vector2};

use crate::camera::Camera2D;

/// An axis-aligned rectangle in world space.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ClipRect {
    /// Lower-left corner in world space.
    pub min: Vector2<f32>,
    /// Upper-right corner in world space.
    pub max: Vector2<f32>,
}

impl ClipRect {
    /// Builds a rectangle from two corners, normalizing the order.
    pub fn new(a: Vector2<f32>, b: Vector2<f32>) -> Self {
        Self {
            min: Vector2::new(a.x.min(b.x), a.y.min(b.y)),
            max: Vector2::new(a.x.max(b.x), a.y.max(b.y)),
        }
    }

    /// Builds a rectangle from a centre and a full extent.
    pub fn from_center_size(center: Vector2<f32>, size: Vector2<f32>) -> Self {
        let half = Vector2::new(size.x.abs() * 0.5, size.y.abs() * 0.5);
        Self::new(center - half, center + half)
    }

    /// Rectangle width in world units, clamped to non-negative.
    pub fn width(&self) -> f32 {
        (self.max.x - self.min.x).max(0.0)
    }

    /// Rectangle height in world units, clamped to non-negative.
    pub fn height(&self) -> f32 {
        (self.max.y - self.min.y).max(0.0)
    }

    /// A rectangle with no area.
    pub fn is_empty(&self) -> bool {
        self.width() <= f32::EPSILON || self.height() <= f32::EPSILON
    }

    /// The overlapping area of two rectangles, if any.
    pub fn intersection(&self, other: &ClipRect) -> Option<Self> {
        let min = Vector2::new(self.min.x.max(other.min.x), self.min.y.max(other.min.y));
        let max = Vector2::new(self.max.x.min(other.max.x), self.max.y.min(other.max.y));
        let rect = Self { min, max };
        (!rect.is_empty()).then_some(rect)
    }

    /// Whether a point is inside the rectangle.
    pub fn contains(&self, point: Point2<f32>) -> bool {
        point.x >= self.min.x
            && point.x <= self.max.x
            && point.y >= self.min.y
            && point.y <= self.max.y
    }

    /// Whether two rectangles overlap.
    pub fn intersects(&self, other: &ClipRect) -> bool {
        self.intersection(other).is_some()
    }

    /// The visible world rectangle of `camera` at `screen_size`.
    pub fn from_camera(camera: &Camera2D, screen_width: f32, screen_height: f32) -> Self {
        let size = camera.visible_world_size(screen_width, screen_height);
        let eye = camera.eye();
        Self::new(
            Vector2::new(eye.x - size.x * 0.5, eye.y - size.y * 0.5),
            Vector2::new(eye.x + size.x * 0.5, eye.y + size.y * 0.5),
        )
    }

    /// Converts this world rectangle into a scissor rectangle in screen pixels.
    ///
    /// The result is clamped to the surface and uses the top-left origin that
    /// `wgpu` expects. `None` means the rectangle is entirely off-screen.
    pub fn to_scissor(
        &self,
        camera: &Camera2D,
        screen_width: f32,
        screen_height: f32,
    ) -> Option<[u32; 4]> {
        let width = screen_width.max(1.0);
        let height = screen_height.max(1.0);

        let a = camera.world_to_screen(Point2::new(self.min.x, self.min.y), width, height);
        let b = camera.world_to_screen(Point2::new(self.max.x, self.max.y), width, height);

        let min_x = a.x.min(b.x).clamp(0.0, width);
        let max_x = a.x.max(b.x).clamp(0.0, width);
        let min_y = a.y.min(b.y).clamp(0.0, height);
        let max_y = a.y.max(b.y).clamp(0.0, height);

        if max_x <= min_x || max_y <= min_y {
            return None;
        }

        Some([
            min_x.floor() as u32,
            min_y.floor() as u32,
            (max_x.ceil() - min_x.floor()) as u32,
            (max_y.ceil() - min_y.floor()) as u32,
        ])
    }
}

/// The whole surface as a scissor rectangle.
pub fn full_scissor(screen_width: f32, screen_height: f32) -> [u32; 4] {
    [
        0,
        0,
        screen_width.max(1.0).ceil() as u32,
        screen_height.max(1.0).ceil() as u32,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn corners_are_normalized() {
        let rect = ClipRect::new(Vector2::new(5.0, 3.0), Vector2::new(-1.0, -2.0));
        assert_eq!(rect.min, Vector2::new(-1.0, -2.0));
        assert_eq!(rect.max, Vector2::new(5.0, 3.0));
        assert_eq!(rect.width(), 6.0);
        assert_eq!(rect.height(), 5.0);
    }

    #[test]
    fn intersection_and_empty_cases() {
        let a = ClipRect::new(Vector2::new(0.0, 0.0), Vector2::new(4.0, 4.0));
        let b = ClipRect::new(Vector2::new(2.0, 2.0), Vector2::new(6.0, 6.0));
        let overlap = a.intersection(&b).expect("overlap");
        assert_eq!(overlap.min, Vector2::new(2.0, 2.0));
        assert_eq!(overlap.max, Vector2::new(4.0, 4.0));

        let c = ClipRect::new(Vector2::new(10.0, 10.0), Vector2::new(12.0, 12.0));
        assert!(a.intersection(&c).is_none());
        assert!(!a.intersects(&c));

        let flat = ClipRect::new(Vector2::new(0.0, 0.0), Vector2::new(4.0, 0.0));
        assert!(flat.is_empty());
    }

    #[test]
    fn camera_rect_matches_the_visible_size() {
        let camera = Camera2D::orthographic_at(Point2::new(2.0, -1.0), 10.0);
        let rect = ClipRect::from_camera(&camera, 800.0, 600.0);

        assert!((rect.width() - 80.0).abs() < 1e-4);
        assert!((rect.height() - 60.0).abs() < 1e-4);
        assert!(rect.contains(Point2::new(2.0, -1.0)));
    }

    #[test]
    fn scissor_is_clamped_and_y_is_flipped() {
        let camera = Camera2D::orthographic_at(Point2::new(0.0, 0.0), 100.0);
        // 800 x 600 at 100 px/m means 8 x 6 world units.
        let rect = ClipRect::new(Vector2::new(-1.0, 0.0), Vector2::new(1.0, 2.0));
        let scissor = rect.to_scissor(&camera, 800.0, 600.0).unwrap();

        // x = 300..500, y (world 0..2) = 300..100 -> screen 100..300.
        assert_eq!(scissor, [300, 100, 200, 200]);
    }

    #[test]
    fn an_offscreen_rect_has_no_scissor() {
        let camera = Camera2D::orthographic(100.0);
        let rect = ClipRect::new(Vector2::new(10.0, 10.0), Vector2::new(11.0, 11.0));
        assert!(rect.to_scissor(&camera, 800.0, 600.0).is_none());
    }
}
