//! Reusable UI canvas geometry: preview placement, hit testing, and drags.
//!
//! The standalone UI editor and the unified editor application share these
//! helpers so preview coordinates, picking, and drag updates stay consistent.

use ignit_ecs::World;
use ignit_editor::{PreviewSurface, PropertyValue};
use ignit_ui::{
    UiComputed, UiDimension, UiDirty, UiDocument, UiDocumentNode, UiForest, UiLayout, UiPoint,
    UiRect, UiSize, UiView,
};

use crate::document::UiEditorDocument;

/// An in-progress canvas drag of an absolutely positioned node.
#[derive(Clone, Debug)]
pub enum CanvasDrag {
    /// Moves a node by updating its `layout.x` and `layout.y` inset offsets.
    Move {
        /// ID of the dragged document node.
        id: String,
        /// Pointer position in canvas coordinates where the drag started.
        start: UiPoint,
        /// Node position in parent-local logical coordinates at drag start.
        base: [f32; 2],
    },
    /// Resizes a node from its bottom-right grip by updating `layout.width`
    /// and `layout.height`.
    Resize {
        /// ID of the resized document node.
        id: String,
        /// Pointer position in canvas coordinates where the drag started.
        start: UiPoint,
        /// Node size in logical coordinates at drag start.
        base: [f32; 2],
    },
}

impl CanvasDrag {
    /// Pointer position in canvas coordinates where the drag started.
    pub fn start_point(&self) -> UiPoint {
        match self {
            Self::Move { start, .. } | Self::Resize { start, .. } => *start,
        }
    }

    /// Property updates for the current pointer position.
    ///
    /// The pointer delta is divided by `zoom` so drags track the pointer one to
    /// one at any canvas zoom. Resize updates clamp the resulting width and
    /// height to at least `8.0`.
    ///
    /// # Examples
    ///
    /// ```
    /// use ignit_ui_editor::CanvasDrag;
    /// use ignit_ui::UiPoint;
    ///
    /// let drag = CanvasDrag::Move {
    ///     id: "node".into(),
    ///     start: UiPoint::new(10.0, 10.0),
    ///     base: [4.0, 8.0],
    /// };
    /// let updates = drag.updates(UiPoint::new(30.0, 20.0), 2.0);
    /// assert_eq!(updates[0], ("layout.x", ignit_editor::PropertyValue::Number(14.0)));
    /// assert_eq!(updates[1], ("layout.y", ignit_editor::PropertyValue::Number(13.0)));
    /// ```
    pub fn updates(&self, pointer: UiPoint, zoom: f32) -> Vec<(&'static str, PropertyValue)> {
        let dx = (pointer.x - self.start_point().x) / zoom.max(0.01);
        let dy = (pointer.y - self.start_point().y) / zoom.max(0.01);
        match self {
            Self::Move { base, .. } => vec![
                ("layout.x", PropertyValue::Number((base[0] + dx) as f64)),
                ("layout.y", PropertyValue::Number((base[1] + dy) as f64)),
            ],
            Self::Resize { base, .. } => vec![
                (
                    "layout.width",
                    PropertyValue::Number((base[0] + dx).max(8.0) as f64),
                ),
                (
                    "layout.height",
                    PropertyValue::Number((base[1] + dy).max(8.0) as f64),
                ),
            ],
        }
    }
}

/// Applies a live layout edit directly to a spawned preview node.
///
/// The canvas updates the document and the preview entity together during a
/// drag so the preview does not have to be despawned and respawned on every
/// pointer frame. The normal document-to-preview sync runs when the drag ends
/// and replaces any temporary state with the committed document values.
pub fn apply_preview_layout_property(
    world: &mut World,
    id: &str,
    property: &str,
    value: &PropertyValue,
) {
    let Some(entity) = world
        .get_resource::<UiForest>()
        .and_then(|forest| forest.find(&id.into()))
    else {
        return;
    };
    let Some(mut layout) = world
        .get_component_store::<UiLayout>()
        .and_then(|store| store.get_component(entity.index).cloned())
        .or_else(|| Some(UiLayout::default()))
    else {
        return;
    };
    let Some(number) = value.number() else {
        return;
    };
    let number = number as f32;
    match property {
        "layout.x" => {
            layout.inset.left = UiDimension::Length(number);
            layout.inset.right = UiDimension::Auto;
        }
        "layout.y" => {
            layout.inset.top = UiDimension::Length(number);
            layout.inset.bottom = UiDimension::Auto;
        }
        "layout.width" => layout.width = UiDimension::Length(number.max(0.0)),
        "layout.height" => layout.height = UiDimension::Length(number.max(0.0)),
        _ => return,
    }
    let _ = world.attach_component(&entity, layout);
    if let Some(store) = world.get_component_store_mut::<UiDirty>() {
        let store = store.get_mut_store();
        let next = store
            .get_component(entity.index)
            .copied()
            .unwrap_or_default()
            | UiDirty::LAYOUT
            | UiDirty::PAINT;
        store.attach(entity.index, next);
    }
}

/// Returns the topmost document node at a logical preview point.
pub fn hit_test_document(world: &World, document: &UiDocument, point: UiPoint) -> Option<String> {
    let forest = world.get_resource::<UiForest>()?;
    let computed = world.get_component_store::<UiComputed>()?;
    let mut best: Option<(usize, i32, String)> = None;
    for root in &document.roots {
        collect_hit(root, 0, point, &forest, &computed, &mut best);
    }
    best.map(|(_, _, id)| id)
}

fn collect_hit(
    node: &UiDocumentNode,
    depth: usize,
    point: UiPoint,
    forest: &UiForest,
    computed: &ignit_ecs::ReadStoreHandle<'_, UiComputed>,
    best: &mut Option<(usize, i32, String)>,
) {
    if let Some(entity) = forest.find(&node.id)
        && let Some(rect) = computed.get_component(entity.index)
        && rect.is_hit(point)
        && best.as_ref().is_none_or(|(best_depth, best_z, _)| {
            depth > *best_depth || (depth == *best_depth && rect.z_index >= *best_z)
        })
    {
        *best = Some((depth, rect.z_index, node.id.to_string()));
    }
    for child in &node.children {
        collect_hit(child, depth + 1, point, forest, computed, best);
    }
}

/// Computed rectangle for a spawned preview node.
pub fn preview_rect(world: &World, id: &str) -> Option<UiRect> {
    let forest = world.get_resource::<UiForest>()?;
    let entity = forest.find(&id.into())?;
    world.get_component_store::<UiComputed>().and_then(|store| {
        store
            .get_component(entity.index)
            .map(|computed| computed.rect)
    })
}

/// Distance from a preview node's bottom-right corner that starts a resize.
pub const PREVIEW_RESIZE_GRIP: f32 = 12.0;

/// Whether a preview-local point is on the bottom-right resize grip of `rect`.
pub fn near_resize_grip(rect: UiRect, point: UiPoint) -> bool {
    let x = rect.x + rect.width;
    let y = rect.y + rect.height;
    (point.x - x).abs() < PREVIEW_RESIZE_GRIP && (point.y - y).abs() < PREVIEW_RESIZE_GRIP
}

/// Starts a move or resize drag for `id`, if the node is absolutely positioned.
pub fn start_drag(
    world: &World,
    document: &UiEditorDocument,
    id: &str,
    point: UiPoint,
    zoom: f32,
) -> Option<CanvasDrag> {
    let node = document
        .document()
        .roots
        .iter()
        .find_map(|root| find_document_node(root, id))?;
    let logical = UiPoint::new(point.x / zoom, point.y / zoom);
    let rect = preview_rect(world, id);
    let near_grip = rect.is_some_and(|rect| near_resize_grip(rect, logical));
    if near_grip {
        let width = match node.layout.width {
            UiDimension::Length(width) => width,
            _ => rect.map(|rect| rect.width).unwrap_or(100.0),
        };
        let height = match node.layout.height {
            UiDimension::Length(height) => height,
            _ => rect.map(|rect| rect.height).unwrap_or(40.0),
        };
        return Some(CanvasDrag::Resize {
            id: id.to_string(),
            start: point,
            base: [width, height],
        });
    }
    // Relative nodes keep participating in layout; dragging adjusts their
    // relative inset offset from the flow position. Absolute nodes use their
    // current position for nodes that were not absolutely positioned yet.
    let x = match (node.layout.position, node.layout.inset.left) {
        (_, UiDimension::Length(value)) => value,
        (ignit_ui::UiPosition::Relative, _) => 0.0,
        _ => local_origin(world, id).map(|point| point.x).unwrap_or(0.0),
    };
    let y = match (node.layout.position, node.layout.inset.top) {
        (_, UiDimension::Length(value)) => value,
        (ignit_ui::UiPosition::Relative, _) => 0.0,
        _ => local_origin(world, id).map(|point| point.y).unwrap_or(0.0),
    };
    Some(CanvasDrag::Move {
        id: id.to_string(),
        start: point,
        base: [x, y],
    })
}

/// Top-left of a node in its parent's coordinate space.
fn local_origin(world: &World, id: &str) -> Option<UiPoint> {
    let forest = world.get_resource::<UiForest>()?;
    let entity = forest.find(&id.into())?;
    let computed = world.get_component_store::<UiComputed>()?;
    let rect = computed.get_component(entity.index)?.rect;
    let nodes = world.get_component_store::<ignit_ui::UiNode>()?;
    let parent = nodes
        .get_component(entity.index)
        .and_then(|node| node.parent);
    let origin = if let Some(parent) = parent {
        computed.get_component(parent.index)?.rect
    } else {
        let views = world.get_component_store::<ignit_ui::UiView>()?;
        let view = views.get_component(entity.index)?;
        UiRect::new(
            view.offset.x,
            view.offset.y,
            view.size.width,
            view.size.height,
        )
    };
    Some(UiPoint::new(rect.x - origin.x, rect.y - origin.y))
}

fn find_document_node<'a>(node: &'a UiDocumentNode, id: &str) -> Option<&'a UiDocumentNode> {
    if node.id.as_str() == id {
        return Some(node);
    }
    node.children
        .iter()
        .find_map(|child| find_document_node(child, id))
}

/// Centres and scales the preview document inside the canvas rectangle.
///
/// `window_scale` is the display's logical-to-physical window scale factor.
/// The preview is painted at `zoom * window_scale` physical pixels per
/// document pixel while its logical offset stays `origin / zoom`, so it fills
/// the same logical canvas area on every display scale.
pub fn preview_view(viewport: UiRect, preview: &PreviewSurface, window_scale: f32) -> UiView {
    let (device_width, device_height) = preview.size();
    let zoom = preview.zoom.max(0.05);
    let window_scale = window_scale.max(0.01);
    let scaled_width = device_width * zoom;
    let scaled_height = device_height * zoom;
    let origin = UiPoint::new(
        viewport.x + (viewport.width - scaled_width).max(0.0) * 0.5 + preview.pan[0],
        viewport.y + (viewport.height - scaled_height).max(0.0) * 0.5 + preview.pan[1],
    );
    UiView {
        size: UiSize::new(device_width, device_height),
        offset: UiPoint::new(origin.x / zoom, origin.y / zoom),
        scale: zoom * window_scale,
        order: 0,
        visible: true,
        modal: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drag_updates_scale_with_zoom_and_clamp_resizes() {
        let drag = CanvasDrag::Move {
            id: "node".into(),
            start: UiPoint::new(10.0, 10.0),
            base: [4.0, 8.0],
        };
        let updates = drag.updates(UiPoint::new(30.0, 20.0), 2.0);
        assert_eq!(updates[0].0, "layout.x");
        assert_eq!(updates[0].1.number(), Some(14.0));
        assert_eq!(updates[1].1.number(), Some(13.0));

        let resize = CanvasDrag::Resize {
            id: "node".into(),
            start: UiPoint::new(0.0, 0.0),
            base: [10.0, 10.0],
        };
        let updates = resize.updates(UiPoint::new(-100.0, -100.0), 1.0);
        assert_eq!(updates[0].1.number(), Some(8.0));
        assert_eq!(updates[1].1.number(), Some(8.0));
    }

    #[test]
    fn preview_property_updates_the_spawned_layout_in_place() {
        let mut world = World::new();
        ignit_ui::init(&mut world);
        ignit_ui::UiBuilder::new()
            .root(UiDocumentNode::new("node").layout(UiLayout::default().size(40.0, 20.0)))
            .build(&mut world)
            .unwrap();
        apply_preview_layout_property(&mut world, "node", "layout.x", &PropertyValue::Number(14.0));
        apply_preview_layout_property(
            &mut world,
            "node",
            "layout.width",
            &PropertyValue::Number(80.0),
        );
        let forest = world.get_resource::<UiForest>().unwrap();
        let entity = forest.find(&"node".into()).unwrap();
        let layouts = world.get_component_store::<UiLayout>().unwrap();
        let layout = layouts.get_component(entity.index).unwrap();
        assert_eq!(layout.position, ignit_ui::UiPosition::Relative);
        assert_eq!(layout.inset.left, UiDimension::Length(14.0));
        assert_eq!(layout.width, UiDimension::Length(80.0));
    }

    #[test]
    fn preview_view_keeps_the_device_aspect_and_scale() {
        let preview = PreviewSurface {
            zoom: 0.5,
            pan: [10.0, 20.0],
            ..Default::default()
        };
        let view = preview_view(UiRect::new(100.0, 50.0, 800.0, 600.0), &preview, 1.0);
        assert_eq!(view.size, UiSize::new(1920.0, 1080.0));
        assert_eq!(view.scale, 0.5);
        assert!(view.offset.x > 0.0);

        let hidpi = preview_view(UiRect::new(100.0, 50.0, 800.0, 600.0), &preview, 1.5);
        assert_eq!(hidpi.size, view.size);
        assert_eq!(hidpi.offset, view.offset);
        assert_eq!(hidpi.scale, 0.75);
    }
}
