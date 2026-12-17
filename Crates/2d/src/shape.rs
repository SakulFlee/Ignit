//! Local-space shape geometry.
//!
//! Every generator in this module follows a single convention:
//!
//! * **+Y is up**, matching world-2D space (screen space flips Y separately).
//! * Triangles are wound **counter-clockwise** in that space.
//! * Geometry is **centred on the local origin**, so the local origin is the
//!   shape's pivot and physics can write a centred pose without render offsets.
//! * `size` is the full local extent `(width, height)` in world units. Outlines
//!   are inscribed in that box, so odd-sided regular polygons are slightly
//!   smaller than `size` along Y.
//!
//! [`ShapeGeometry`] is the single source of truth: the same description
//! produces render vertices and a [`ShapeCollider`], so rendering and physics
//! cannot drift apart.

use cgmath::Vector2;

use crate::vertex::Vertex2D;

/// Number of segments used to approximate a circle.
pub const CIRCLE_SEGMENTS: u32 = 32;

/// Fill mode for shapes.
///
/// Only solid fills are implemented. World-2D has no texture atlas binding, so
/// the former `Textured` variant was removed rather than advertising behaviour
/// the shader does not provide. `Vertex2D::texcoord` remains because the text
/// renderer shares the vertex format.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FillMode {
    /// Solid color fill.
    Solid,
}

/// The geometry family of a 2D shape.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShapeKind {
    /// Axis-aligned rectangle filling `size`.
    Rect,
    /// Isosceles triangle pointing towards +Y, filling `size`.
    Triangle,
    /// Circle — or axis-aligned ellipse — inscribed in `size`.
    Circle,
    /// Regular polygon with at least 3 edges inscribed in `size`.
    Polygon(u32),
}

impl ShapeKind {
    /// Number of outline points this kind generates.
    pub fn edge_count(&self) -> u32 {
        match self {
            Self::Rect => 4,
            Self::Triangle => 3,
            Self::Circle => CIRCLE_SEGMENTS,
            Self::Polygon(edges) => (*edges).max(3),
        }
    }
}

/// A shape's local-space geometry: its kind and full extent.
///
/// This is deliberately independent of color and fill, so colliders can be
/// derived from the same description that produces render vertices.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShapeGeometry {
    /// Geometry family of the shape.
    pub kind: ShapeKind,
    /// Full local extent `(width, height)` in world units.
    pub size: Vector2<f32>,
}

impl ShapeGeometry {
    /// Creates geometry, clamping polygon edges to at least 3 and negative
    /// extents to zero.
    pub fn new(kind: ShapeKind, size: Vector2<f32>) -> Self {
        let kind = match kind {
            ShapeKind::Polygon(edges) => ShapeKind::Polygon(edges.max(3)),
            other => other,
        };

        Self {
            kind,
            size: Vector2::new(size.x.max(0.0), size.y.max(0.0)),
        }
    }

    /// Creates rectangle geometry with the given full extent.
    pub fn quad(size: Vector2<f32>) -> Self {
        Self::new(ShapeKind::Rect, size)
    }

    /// Creates triangle geometry with the given full extent.
    pub fn triangle(size: Vector2<f32>) -> Self {
        Self::new(ShapeKind::Triangle, size)
    }

    /// A circle with `radius`, stored as a square extent of `2 * radius`.
    pub fn circle(radius: f32) -> Self {
        let diameter = (radius * 2.0).max(0.0);
        Self::new(ShapeKind::Circle, Vector2::new(diameter, diameter))
    }

    /// Creates regular polygon geometry with `edges` sides (minimum 3).
    pub fn polygon(edges: u32, size: Vector2<f32>) -> Self {
        Self::new(ShapeKind::Polygon(edges), size)
    }

    /// Half of [`size`](Self::size).
    pub fn half_extents(&self) -> Vector2<f32> {
        self.size / 2.0
    }

    /// Outline points in local space, counter-clockwise, centred on the origin.
    pub fn outline(&self) -> Vec<Vector2<f32>> {
        let half = self.half_extents();

        match self.kind {
            ShapeKind::Rect => vec![
                Vector2::new(-half.x, -half.y),
                Vector2::new(half.x, -half.y),
                Vector2::new(half.x, half.y),
                Vector2::new(-half.x, half.y),
            ],
            ShapeKind::Triangle => vec![
                Vector2::new(0.0, half.y),
                Vector2::new(-half.x, -half.y),
                Vector2::new(half.x, -half.y),
            ],
            ShapeKind::Circle | ShapeKind::Polygon(_) => ring(self.kind.edge_count(), half),
        }
    }

    /// Local-space axis-aligned bounds as `(min, max)`.
    ///
    /// Computed from the outline rather than from `size`, because regular
    /// polygons with an odd number of edges do not reach the full extent.
    pub fn bounds(&self) -> (Vector2<f32>, Vector2<f32>) {
        bounds_of(&self.outline())
    }

    /// Generates the triangle list for this shape.
    pub fn vertices(&self, color: [f32; 4]) -> Vec<Vertex2D> {
        let outline = self.outline();

        match self.kind {
            ShapeKind::Rect => {
                // Two triangles, keeping the winding counter-clockwise.
                let (bl, br, tr, tl) = (outline[0], outline[1], outline[2], outline[3]);
                vec![
                    vertex(bl, color),
                    vertex(br, color),
                    vertex(tr, color),
                    vertex(bl, color),
                    vertex(tr, color),
                    vertex(tl, color),
                ]
            }
            ShapeKind::Triangle => outline.iter().map(|point| vertex(*point, color)).collect(),
            ShapeKind::Circle | ShapeKind::Polygon(_) => fan(&outline, color),
        }
    }

    /// Builds a collider that matches this geometry.
    ///
    /// Rectangles become cuboids and uniform circles become balls. Triangles,
    /// polygons, and non-uniform circles become convex polygons built from the
    /// rendered outline.
    pub fn collider(&self) -> ShapeCollider {
        match self.kind {
            ShapeKind::Rect => ShapeCollider::cuboid(self.half_extents()),
            ShapeKind::Triangle | ShapeKind::Polygon(_) => ShapeCollider::convex(self.outline()),
            ShapeKind::Circle => {
                let half = self.half_extents();
                if (half.x - half.y).abs() <= 1e-4 {
                    ShapeCollider::ball(half.x)
                } else {
                    // Rapier has no ellipse; use the exact rendered outline.
                    ShapeCollider::convex(self.outline())
                }
            }
        }
    }
}

/// A collider primitive in local space.
///
/// This is the engine-side description of a collider. Physics backends convert
/// it; nothing here depends on a specific physics crate.
#[derive(Debug, Clone, PartialEq)]
pub enum ColliderShape {
    /// Axis-aligned box.
    Cuboid {
        /// Half-width and half-height of the box.
        half_extents: Vector2<f32>,
    },
    /// Circle.
    Ball {
        /// Circle radius in world units.
        radius: f32,
    },
    /// Convex polygon, counter-clockwise around its own centroid.
    ConvexPolygon {
        /// Outline vertices in local space, counter-clockwise.
        points: Vec<Vector2<f32>>,
    },
}

/// A collider with its local-space offset from the entity origin.
#[derive(Debug, Clone, PartialEq)]
pub struct ShapeCollider {
    /// Local-space collider primitive.
    pub shape: ColliderShape,
    /// Translation from the entity origin to the collider's centre.
    pub offset: Vector2<f32>,
}

impl ShapeCollider {
    /// Creates a centred cuboid collider from half-extents.
    pub fn cuboid(half_extents: Vector2<f32>) -> Self {
        Self {
            shape: ColliderShape::Cuboid { half_extents },
            offset: Vector2::new(0.0, 0.0),
        }
    }

    /// Creates a centred circular collider.
    pub fn ball(radius: f32) -> Self {
        Self {
            shape: ColliderShape::Ball { radius },
            offset: Vector2::new(0.0, 0.0),
        }
    }

    /// Creates a centred convex polygon collider from local points.
    pub fn convex(points: Vec<Vector2<f32>>) -> Self {
        Self {
            shape: ColliderShape::ConvexPolygon { points },
            offset: Vector2::new(0.0, 0.0),
        }
    }

    /// Moves the collider within the entity's local space.
    pub fn translated(mut self, offset: Vector2<f32>) -> Self {
        self.offset += offset;
        self
    }

    /// Local-space axis-aligned bounds as `(min, max)`, including the offset.
    pub fn bounds(&self) -> (Vector2<f32>, Vector2<f32>) {
        let (min, max) = match &self.shape {
            ColliderShape::Cuboid { half_extents } => (-*half_extents, *half_extents),
            ColliderShape::Ball { radius } => {
                let extent = Vector2::new(*radius, *radius);
                (-extent, extent)
            }
            ColliderShape::ConvexPolygon { points } => bounds_of(points),
        };

        (min + self.offset, max + self.offset)
    }
}

/// Descriptor for generating a 2D shape.
#[derive(Debug, Clone)]
pub struct ShapeDescriptor {
    /// Geometry family.
    pub kind: ShapeKind,
    /// RGBA color for the shape.
    pub color: [f32; 4],
    /// Fill mode (solid or textured).
    pub fill: FillMode,
}

impl Default for ShapeDescriptor {
    fn default() -> Self {
        Self::solid_quad([1.0, 1.0, 1.0, 1.0])
    }
}

impl ShapeDescriptor {
    /// Creates a solid-filled descriptor for `kind` and `color`.
    pub fn solid(kind: ShapeKind, color: [f32; 4]) -> Self {
        Self {
            kind,
            color,
            fill: FillMode::Solid,
        }
    }

    /// Creates a solid rectangle descriptor.
    pub fn solid_quad(color: [f32; 4]) -> Self {
        Self::solid(ShapeKind::Rect, color)
    }

    /// Creates a solid triangle descriptor.
    pub fn solid_triangle(color: [f32; 4]) -> Self {
        Self::solid(ShapeKind::Triangle, color)
    }

    /// Creates a solid circle descriptor.
    pub fn solid_circle(color: [f32; 4]) -> Self {
        Self::solid(ShapeKind::Circle, color)
    }

    /// Creates a solid regular polygon descriptor with at least three edges.
    pub fn solid_polygon(edges: u32, color: [f32; 4]) -> Self {
        Self::solid(ShapeKind::Polygon(edges.max(3)), color)
    }

    /// The colour-free geometry of this descriptor at `size`.
    pub fn geometry(&self, size: Vector2<f32>) -> ShapeGeometry {
        ShapeGeometry::new(self.kind, size)
    }
}

/// Generates vertices for a shape centred on the local origin.
///
/// See the [module docs](self) for the coordinate and winding conventions.
pub fn generate_shape_vertices(
    descriptor: &ShapeDescriptor,
    width: f32,
    height: f32,
) -> Vec<Vertex2D> {
    descriptor
        .geometry(Vector2::new(width, height))
        .vertices(descriptor.color)
}

/// Generates vertices for a filled rectangle centred on `centre`.
pub fn generate_rect(centre: [f32; 2], width: f32, height: f32, color: [f32; 4]) -> Vec<Vertex2D> {
    let mut vertices = ShapeGeometry::quad(Vector2::new(width, height)).vertices(color);
    translate(&mut vertices, centre);
    vertices
}

/// Generates vertices for a filled circle centred on `centre`.
pub fn generate_circle(
    centre: [f32; 2],
    radius: f32,
    segments: u32,
    color: [f32; 4],
) -> Vec<Vertex2D> {
    let geometry =
        ShapeGeometry::polygon(segments.max(3), Vector2::new(radius * 2.0, radius * 2.0));
    let mut vertices = geometry.vertices(color);
    translate(&mut vertices, centre);
    vertices
}

/// Generates indices for a shape (sequential 0, 1, 2, 3, ...).
pub fn generate_indices(vertex_count: u32) -> Vec<u32> {
    (0..vertex_count).collect()
}

/// Regular polygon outline inscribed in `half`, counter-clockwise from +X.
fn ring(edges: u32, half: Vector2<f32>) -> Vec<Vector2<f32>> {
    let edges = edges.max(3);
    (0..edges)
        .map(|index| {
            let angle = index as f32 * std::f32::consts::TAU / edges as f32;
            Vector2::new(angle.cos() * half.x, angle.sin() * half.y)
        })
        .collect()
}

/// Triangle fan around the origin.
fn fan(outline: &[Vector2<f32>], color: [f32; 4]) -> Vec<Vertex2D> {
    let centre = Vertex2D::new([0.0, 0.0], color);
    let mut vertices = Vec::with_capacity(outline.len() * 3);

    for (index, point) in outline.iter().enumerate() {
        let next = outline[(index + 1) % outline.len()];
        vertices.push(centre);
        vertices.push(vertex(*point, color));
        vertices.push(vertex(next, color));
    }

    vertices
}

fn vertex(position: Vector2<f32>, color: [f32; 4]) -> Vertex2D {
    Vertex2D::new([position.x, position.y], color)
}

fn translate(vertices: &mut [Vertex2D], offset: [f32; 2]) {
    for vertex in vertices {
        vertex.position[0] += offset[0];
        vertex.position[1] += offset[1];
    }
}

fn bounds_of(points: &[Vector2<f32>]) -> (Vector2<f32>, Vector2<f32>) {
    let mut min = Vector2::new(f32::INFINITY, f32::INFINITY);
    let mut max = Vector2::new(f32::NEG_INFINITY, f32::NEG_INFINITY);

    for point in points {
        min.x = min.x.min(point.x);
        min.y = min.y.min(point.y);
        max.x = max.x.max(point.x);
        max.y = max.y.max(point.y);
    }

    (min, max)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid() -> [f32; 4] {
        [1.0, 1.0, 1.0, 1.0]
    }

    fn vertex_bounds(vertices: &[Vertex2D]) -> (Vector2<f32>, Vector2<f32>) {
        let points: Vec<Vector2<f32>> = vertices
            .iter()
            .map(|vertex| Vector2::new(vertex.position[0], vertex.position[1]))
            .collect();
        bounds_of(&points)
    }

    fn assert_close(actual: f32, expected: f32) {
        assert!(
            (actual - expected).abs() < 1e-4,
            "expected {expected}, got {actual}"
        );
    }

    /// Signed area of a triangle; positive means counter-clockwise.
    fn signed_area(a: Vector2<f32>, b: Vector2<f32>, c: Vector2<f32>) -> f32 {
        (b.x - a.x) * (c.y - a.y) - (c.x - a.x) * (b.y - a.y)
    }

    fn every_shape() -> Vec<ShapeGeometry> {
        vec![
            ShapeGeometry::quad(Vector2::new(2.0, 4.0)),
            ShapeGeometry::triangle(Vector2::new(2.0, 4.0)),
            ShapeGeometry::circle(1.0),
            ShapeGeometry::polygon(6, Vector2::new(2.0, 2.0)),
            ShapeGeometry::polygon(3, Vector2::new(2.0, 2.0)),
        ]
    }

    #[test]
    fn quad_vertices_count() {
        let desc = ShapeDescriptor::solid_quad(solid());
        let verts = generate_shape_vertices(&desc, 100.0, 100.0);
        assert_eq!(verts.len(), 6); // 2 triangles * 3 vertices
    }

    #[test]
    fn triangle_vertices_count() {
        let desc = ShapeDescriptor::solid_triangle(solid());
        let verts = generate_shape_vertices(&desc, 100.0, 100.0);
        assert_eq!(verts.len(), 3);
    }

    #[test]
    fn polygon_vertices_count() {
        let desc = ShapeDescriptor::solid_polygon(8, solid());
        let verts = generate_shape_vertices(&desc, 100.0, 100.0);
        assert_eq!(verts.len(), 8 * 3); // 8 triangles
    }

    #[test]
    fn circle_vertices_count() {
        let desc = ShapeDescriptor::solid_circle(solid());
        let verts = generate_shape_vertices(&desc, 100.0, 100.0);
        assert_eq!(verts.len(), CIRCLE_SEGMENTS as usize * 3);
    }

    #[test]
    fn rect_vertices_count() {
        let verts = generate_rect([0.0, 0.0], 100.0, 50.0, [1.0, 0.0, 0.0, 1.0]);
        assert_eq!(verts.len(), 6);
    }

    #[test]
    fn indices_sequential() {
        let indices = generate_indices(6);
        assert_eq!(indices, vec![0, 1, 2, 3, 4, 5]);
    }

    #[test]
    fn default_shape_is_quad() {
        assert_eq!(ShapeDescriptor::default().kind, ShapeKind::Rect);
    }

    #[test]
    fn centred_kinds_have_a_centred_bounding_box() {
        // Rect, triangle, and circle are symmetric about both axes.
        for geometry in [
            ShapeGeometry::quad(Vector2::new(2.0, 4.0)),
            ShapeGeometry::triangle(Vector2::new(2.0, 4.0)),
            ShapeGeometry::circle(1.0),
        ] {
            let (min, max) = vertex_bounds(&geometry.vertices(solid()));
            assert_close(min.x + max.x, 0.0);
            assert_close(min.y + max.y, 0.0);
        }
    }

    #[test]
    fn polygons_are_centred_on_their_centroid() {
        // A regular polygon is centred on its centroid. Its bounding box is
        // only symmetric for some edge counts, which is why `bounds` derives
        // from the outline instead of from `size`.
        for edges in [3, 5, 6, 8] {
            let geometry = ShapeGeometry::polygon(edges, Vector2::new(2.0, 2.0));
            let outline = geometry.outline();
            let sum = outline
                .iter()
                .fold(Vector2::new(0.0, 0.0), |acc, point| acc + point);
            let centroid = sum / outline.len() as f32;

            assert_close(centroid.x, 0.0);
            assert_close(centroid.y, 0.0);
        }
    }

    #[test]
    fn every_triangle_is_counter_clockwise() {
        for geometry in every_shape() {
            let vertices = geometry.vertices(solid());
            for triangle in vertices.as_chunks::<3>().0 {
                let points: Vec<Vector2<f32>> = triangle
                    .iter()
                    .map(|vertex| Vector2::new(vertex.position[0], vertex.position[1]))
                    .collect();
                let area = signed_area(points[0], points[1], points[2]);
                assert!(
                    area > 0.0,
                    "{:?} produced a clockwise triangle with area {area}",
                    geometry.kind
                );
            }
        }
    }

    #[test]
    fn triangle_points_up() {
        let geometry = ShapeGeometry::triangle(Vector2::new(2.0, 2.0));
        let (min, max) = vertex_bounds(&geometry.vertices(solid()));
        assert_close(min.y, -1.0);
        assert_close(max.y, 1.0);

        // The single vertex on the top edge is centred horizontally.
        let apex = geometry
            .vertices(solid())
            .into_iter()
            .find(|vertex| (vertex.position[1] - 1.0).abs() < 1e-4)
            .expect("triangle must have an apex at +Y");
        assert_close(apex.position[0], 0.0);
    }

    #[test]
    fn rect_and_circle_are_centre_based() {
        let rect = generate_rect([10.0, -5.0], 4.0, 2.0, solid());
        let (min, max) = vertex_bounds(&rect);
        assert_close(min.x, 8.0);
        assert_close(max.x, 12.0);
        assert_close(min.y, -6.0);
        assert_close(max.y, -4.0);

        let circle = generate_circle([10.0, -5.0], 3.0, 16, solid());
        let (min, max) = vertex_bounds(&circle);
        assert_close(min.x, 7.0);
        assert_close(max.x, 13.0);
        assert_close(min.y, -8.0);
        assert_close(max.y, -2.0);
    }

    #[test]
    fn collider_bounds_match_render_bounds() {
        for geometry in every_shape() {
            let (render_min, render_max) = vertex_bounds(&geometry.vertices(solid()));
            let (collider_min, collider_max) = geometry.collider().bounds();

            for (render, collider) in [
                (render_min.x, collider_min.x),
                (render_min.y, collider_min.y),
                (render_max.x, collider_max.x),
                (render_max.y, collider_max.y),
            ] {
                // Convex colliders reuse the exact render outline, so the only
                // tolerance needed is for the cuboid/ball fast paths.
                assert!(
                    (render - collider).abs() < 1e-4,
                    "{:?}: render bound {render} != collider bound {collider}",
                    geometry.kind
                );
            }
        }
    }

    #[test]
    fn rectangles_produce_cuboids() {
        let collider = ShapeGeometry::quad(Vector2::new(2.0, 4.0)).collider();
        assert_eq!(
            collider.shape,
            ColliderShape::Cuboid {
                half_extents: Vector2::new(1.0, 2.0)
            }
        );
        assert_eq!(collider.offset, Vector2::new(0.0, 0.0));
    }

    #[test]
    fn circles_produce_balls() {
        let collider = ShapeGeometry::circle(0.75).collider();
        assert_eq!(collider.shape, ColliderShape::Ball { radius: 0.75 });
    }

    #[test]
    fn non_uniform_circles_fall_back_to_convex_outlines() {
        let collider = ShapeGeometry::new(ShapeKind::Circle, Vector2::new(4.0, 2.0)).collider();
        match collider.shape {
            ColliderShape::ConvexPolygon { points } => {
                assert_eq!(points.len(), CIRCLE_SEGMENTS as usize)
            }
            other => panic!("expected a convex polygon, got {other:?}"),
        }
    }

    #[test]
    fn collider_offset_moves_its_bounds() {
        let collider = ShapeGeometry::quad(Vector2::new(2.0, 2.0))
            .collider()
            .translated(Vector2::new(5.0, -3.0));
        let (min, max) = collider.bounds();
        assert_close(min.x, 4.0);
        assert_close(max.x, 6.0);
        assert_close(min.y, -4.0);
        assert_close(max.y, -2.0);
    }
}
