//! Conversions between serializable 2D scene documents and ECS components.
//!
//! The document model lives in `ignit_2d::document` and has no ECS dependency.
//! These helpers bridge it to [`Shape2D`] and [`Camera2DComponent`] without
//! changing the document crate's dependency graph. The `Transform2D` half of
//! the conversion lives in `ignit_2d::document` as `Scene2DTransform`.

use cgmath::Vector2;
use ignit_2d::ClipRect;
use ignit_2d::document::{
    Scene2DCamera, Scene2DClipRect, Scene2DPhysics, Scene2DShape as Scene2DShapeDocument,
    Scene2DTransform,
};

use crate::components::{Camera2DComponent, Shape2D};

impl Shape2D {
    /// Builds a runtime [`Shape2D`] from a serializable document shape.
    ///
    /// The shape's transform, ID, label, and physics declaration stay in the
    /// document; this copies the rendered descriptor, size, pivot, draw order,
    /// visibility, and clip rectangle.
    pub fn from_scene_2d(shape: &Scene2DShapeDocument) -> Self {
        let mut runtime = Self::new(
            shape.descriptor(),
            Vector2::new(shape.size[0], shape.size[1]),
        );
        runtime.pivot = Vector2::new(shape.pivot[0], shape.pivot[1]);
        runtime.z = shape.z;
        runtime.visible = shape.visible;
        runtime.clip = shape.clip.map(ClipRect::from);
        runtime
    }

    /// Projects this runtime shape into a serializable document shape.
    ///
    /// The caller supplies the transform because [`Shape2D`] stores its
    /// placement in a separate `Transform2D` component. The resulting document
    /// shape has no ID, label, or physics declaration; set those fields on the
    /// returned value when authoring.
    pub fn to_scene_2d(&self, transform: Scene2DTransform) -> Scene2DShapeDocument {
        let mut document = Scene2DShapeDocument::from_descriptor(&self.descriptor, self.size);
        document.transform = transform;
        document.pivot = [self.pivot.x, self.pivot.y];
        document.z = self.z;
        document.visible = self.visible;
        document.clip = self.clip.map(Scene2DClipRect::from);
        document
    }
}

impl From<&Scene2DShapeDocument> for Shape2D {
    fn from(shape: &Scene2DShapeDocument) -> Self {
        Self::from_scene_2d(shape)
    }
}

impl Camera2DComponent {
    /// Builds a 2D camera component from a serializable document camera.
    pub fn from_scene_2d(camera: &Scene2DCamera) -> Self {
        Self(camera.to_camera_2d())
    }

    /// Projects this camera component into a serializable document camera.
    pub fn to_scene_2d(&self) -> Scene2DCamera {
        Scene2DCamera::from(&self.0)
    }
}

impl From<&Scene2DCamera> for Camera2DComponent {
    fn from(camera: &Scene2DCamera) -> Self {
        Self::from_scene_2d(camera)
    }
}

/// Converts a runtime [`Shape2D`] and transform into a document shape,
/// optionally attaching a physics declaration.
///
/// This is a convenience wrapper around [`Shape2D::to_scene_2d`].
pub fn scene_2d_shape_from_runtime(
    shape: &Shape2D,
    transform: Scene2DTransform,
    physics: Option<Scene2DPhysics>,
) -> Scene2DShapeDocument {
    let mut document = shape.to_scene_2d(transform);
    document.physics = physics;
    document
}

#[cfg(test)]
mod tests {
    use super::*;
    use cgmath::Vector2;
    use ignit_2d::document::{Scene2DCamera, Scene2DClipRect, Scene2DShapeKind, Scene2DTransform};
    use ignit_2d::{ShapeKind, shape};

    #[test]
    fn shape_2d_round_trips_through_the_document_shape() {
        let document_shape = Scene2DShapeDocument {
            id: Some("crate".into()),
            label: Some("Crate".into()),
            shape: Scene2DShapeKind::Polygon { edges: 6 },
            size: [2.5, 1.25],
            transform: Scene2DTransform::new([3.0, -4.0], 0.5, [2.0, 0.75]),
            color: [0.2, 0.4, 0.6, 0.8],
            pivot: [0.0, 1.0],
            z: 5.0,
            visible: false,
            clip: Some(Scene2DClipRect {
                min: [-1.0, -2.0],
                max: [4.0, 5.0],
            }),
            physics: Some(Scene2DPhysics::default()),
        };

        let runtime = Shape2D::from_scene_2d(&document_shape);
        assert_eq!(runtime.descriptor.kind, ShapeKind::Polygon(6));
        assert_eq!(runtime.descriptor.color, document_shape.color);
        assert_eq!(runtime.size, Vector2::new(2.5, 1.25));
        assert_eq!(runtime.pivot, Vector2::new(0.0, 1.0));
        assert_eq!(runtime.z, 5.0);
        assert!(!runtime.visible);
        assert_eq!(
            runtime.clip,
            Some(ClipRect::from(document_shape.clip.unwrap()))
        );
        assert_eq!(runtime.vertices(), document_shape.vertices());
        assert_eq!(runtime.to_collider_2d(), document_shape.collider());

        let mut projected = runtime.to_scene_2d(document_shape.transform);
        assert_eq!(projected.shape, Scene2DShapeKind::Polygon { edges: 6 });
        assert_eq!(projected.size, document_shape.size);
        assert_eq!(projected.color, document_shape.color);
        assert_eq!(projected.pivot, document_shape.pivot);
        assert_eq!(projected.z, document_shape.z);
        assert_eq!(projected.visible, document_shape.visible);
        assert_eq!(projected.clip, document_shape.clip);
        assert_eq!(projected.transform, document_shape.transform);

        projected.physics = Some(Scene2DPhysics::default());
        assert_eq!(projected.physics, document_shape.physics);
        assert_eq!(Shape2D::from(&document_shape).size, runtime.size);

        let with_physics = scene_2d_shape_from_runtime(
            &runtime,
            document_shape.transform,
            Some(Scene2DPhysics::default()),
        );
        assert!(with_physics.physics.is_some());
    }

    #[test]
    fn shape_2d_matches_shape_geometry_for_each_kind() {
        for kind in [
            Scene2DShapeKind::Rect,
            Scene2DShapeKind::Triangle,
            Scene2DShapeKind::Circle,
            Scene2DShapeKind::Polygon { edges: 8 },
        ] {
            let document_shape = Scene2DShapeDocument::new(kind, [2.0, 3.0], [1.0; 4]);
            let runtime = Shape2D::from_scene_2d(&document_shape);
            let vertices = shape::generate_shape_vertices(&runtime.descriptor, 2.0, 3.0);
            let mut treated = runtime.clone();
            treated.pivot = Vector2::new(0.5, 0.5);
            assert_eq!(treated.vertices(), vertices);
        }
    }

    #[test]
    fn camera_component_round_trips_through_document_camera() {
        let orthographic = Scene2DCamera::orthographic_at([4.0, -3.0], 32.0);
        let component = Camera2DComponent::from_scene_2d(&orthographic);
        assert_eq!(component.to_scene_2d(), orthographic);
        assert_eq!(
            Camera2DComponent::from(&orthographic).to_scene_2d(),
            orthographic
        );

        let perspective = Scene2DCamera::perspective([1.0, 2.0, 3.0], 60.0, 0.1, 500.0);
        let component = Camera2DComponent::from_scene_2d(&perspective);
        let back = component.to_scene_2d();
        match back.projection {
            ignit_2d::Scene2DCameraProjection::Perspective {
                eye,
                fov_degrees,
                near,
                far,
            } => {
                assert_eq!(eye, [1.0, 2.0, 3.0]);
                assert!((fov_degrees - 60.0).abs() < 1e-4);
                assert_eq!(near, 0.1);
                assert_eq!(far, 500.0);
            }
            other => panic!("expected perspective, got {other:?}"),
        }
    }
}
