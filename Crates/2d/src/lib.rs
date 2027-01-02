//! # Ignit 2D
//!
//! 2D rendering primitives for the Ignit engine.
//!
//! Provides:
//! - [`Camera2D`] — orthographic and perspective cameras for 2D rendering
//! - [`ShapeDescriptor`] — shape generation (triangle, quad, circle, polygon)
//! - [`ShapeGeometry`] — colour-free geometry shared by rendering and colliders
//! - [`ShapeCollider`] — backend-agnostic collider derived from that geometry
//! - [`Vertex2D`] — vertex format for 2D rendering
//! - [`Batch2D`] — batched rendering with per-clip draw ranges
//! - [`ClipRect`] — world-space clipping converted to a scissor rectangle
//! - [`document`] — serializable 2D scene documents ([`Scene2D`],
//!   [`Scene2DShape`], [`Scene2DCamera`], [`Scene2DPhysics`]) with conversions
//!   to the runtime geometry and camera types
//!
//! ## Quick Start
//!
//! ```
//! use ignit_2d::{Batch2D, Camera2D, ShapeDescriptor, shape};
//!
//! // Create a camera.
//! let camera = Camera2D::orthographic(1.0);
//!
//! // Generate shape vertices.
//! let shape = ShapeDescriptor::solid_quad([1.0, 0.0, 0.0, 1.0]);
//! let vertices = shape::generate_shape_vertices(&shape, 100.0, 100.0);
//!
//! // Collect them into a render batch.
//! let mut batch = Batch2D::new();
//! batch.push_shape(&vertices);
//!
//! # let _ = camera;
//! assert!(!batch.is_empty());
//! ```

pub mod batch;
pub mod camera;
pub mod clip;
pub mod document;
pub mod scene;
pub mod shape;
pub mod vertex;

pub use batch::{Batch2D, DrawCall};
pub use camera::Camera2D;
pub use clip::{ClipRect, full_scissor};
pub use document::{
    DEFAULT_SCENE_2D_PIXELS_PER_METER, DEFAULT_SCENE_2D_RATE_HZ, Scene2D, Scene2DCamera,
    Scene2DCameraProjection, Scene2DClipRect, Scene2DCollider, Scene2DGroup, Scene2DMotion,
    Scene2DParent, Scene2DPhysics, Scene2DPhysicsSettings, Scene2DShape, Scene2DShapeKind,
    Scene2DTransform, compose_transforms, inverse_transform_point, local_transform_from_world,
};
pub use scene::{Scene2DBatch, Scene2DStats, Scene2DViewport};
pub use shape::{
    ColliderShape, FillMode, ShapeCollider, ShapeDescriptor, ShapeGeometry, ShapeKind,
};
pub use vertex::Vertex2D;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn camera_and_shape_integration() {
        let camera = Camera2D::orthographic(1.0);
        let shape = ShapeDescriptor::solid_quad([1.0, 0.0, 0.0, 1.0]);
        let vertices = shape::generate_shape_vertices(&shape, 100.0, 100.0);

        let mut batch = Batch2D::new();
        batch.push_shape(&vertices);

        assert_eq!(batch.vertex_count(), 6);

        // Transform vertices using camera
        let mvp = camera.build_view_projection_matrix(800.0, 600.0);
        for v in &batch.vertices {
            let clip = mvp * cgmath::Vector4::new(v.position[0], v.position[1], 0.0, 1.0);
            assert!(clip.x.is_finite());
            assert!(clip.y.is_finite());
        }
    }

    #[test]
    fn batch_rendering_pipeline() {
        let mut batch = Batch2D::new();

        // Add a quad
        let quad = ShapeDescriptor::solid_quad([1.0, 0.0, 0.0, 1.0]);
        batch.push_shape(&shape::generate_shape_vertices(&quad, 50.0, 50.0));

        // Add a circle
        batch.push_shape(&shape::generate_circle(
            [0.0, 0.0],
            25.0,
            16,
            [0.0, 1.0, 0.0, 1.0],
        ));

        // Add a triangle
        let tri = ShapeDescriptor::solid_triangle([0.0, 0.0, 1.0, 1.0]);
        batch.push_shape(&shape::generate_shape_vertices(&tri, 40.0, 40.0));

        // Every shape shares the same clip state, so it is one draw call.
        assert_eq!(batch.draw_call_count(), 1);
        assert_eq!(batch.vertex_count(), 6 + 48 + 3); // quad + circle(16*3) + triangle
    }
}
