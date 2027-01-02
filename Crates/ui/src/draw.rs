//! Renderer-agnostic draw list built from resolved ECS state.

use ignit_ecs::{Entity, World};

use crate::focus::UiFocusState;
use crate::geometry::{UiPoint, UiRect};
use crate::layout::{UiAlign, UiFlexDirection, UiJustify, UiLayout};
use crate::node::{UiComputed, UiNode, UiScroll};
use crate::style::{UiImage, UiResolvedStyle, UiResolvedTextStyle, UiText, UiTextAlign};
use crate::widgets::{UiWidget, UiWidgetSpec};

#[derive(Clone, Debug)]
/// One renderer-agnostic paint command produced from resolved UI state.
pub enum UiDrawCommand {
    /// Soft drop shadow behind a rounded rectangle.
    Shadow {
        /// Entity that owns the painted node.
        entity: Entity,
        /// Shadow bounds before offset/blur.
        rect: UiRect,
        /// Linear RGBA shadow color.
        color: [f32; 4],
        /// Offset of the shadow from the rect.
        offset: UiPoint,
        /// Blur radius in logical pixels.
        blur: f32,
        /// Spread radius in logical pixels.
        spread: f32,
        /// Corner radii `[top_left, top_right, bottom_right, bottom_left]`.
        radius: [f32; 4],
        /// Optional clip rectangle.
        clip: Option<UiRect>,
    },
    /// Solid rounded rectangle fill.
    Rect {
        /// Entity that owns the painted node.
        entity: Entity,
        /// Rectangle to fill.
        rect: UiRect,
        /// Linear RGBA fill color.
        color: [f32; 4],
        /// Corner radii `[top_left, top_right, bottom_right, bottom_left]`.
        radius: [f32; 4],
        /// Optional clip rectangle.
        clip: Option<UiRect>,
    },
    /// Stroked rounded rectangle border.
    Border {
        /// Entity that owns the painted node.
        entity: Entity,
        /// Rectangle to stroke.
        rect: UiRect,
        /// Border width in logical pixels.
        width: f32,
        /// Linear RGBA border color.
        color: [f32; 4],
        /// Corner radii `[top_left, top_right, bottom_right, bottom_left]`.
        radius: [f32; 4],
        /// Optional clip rectangle.
        clip: Option<UiRect>,
    },
    /// Shaped text run.
    Text {
        /// Entity that owns the text node.
        entity: Entity,
        /// Layout rectangle for the text run.
        rect: UiRect,
        /// Text content to shape and paint.
        text: String,
        /// Resolved typography and text color.
        style: UiResolvedTextStyle,
        /// Optional clip rectangle.
        clip: Option<UiRect>,
        /// Optional byte cursor index for an editable caret.
        caret: Option<usize>,
        /// Byte range highlighted behind the text, used by editable fields.
        selection: Option<(usize, usize)>,
    },
    /// Textured image quad.
    Image {
        /// Entity that owns the image node.
        entity: Entity,
        /// Rectangle to fill.
        rect: UiRect,
        /// Texture asset key registered with the renderer.
        texture: String,
        /// Linear RGBA tint multiplier.
        tint: [f32; 4],
        /// UV rectangle `[u0, v0, u1, v1]`.
        uv: [f32; 4],
        /// Optional nine-slice margins `[left, right, top, bottom]`.
        nine_slice: Option<[f32; 4]>,
        /// Optional clip rectangle.
        clip: Option<UiRect>,
    },
    /// Horizontal rule line.
    Line {
        /// Entity that owns the painted node.
        entity: Entity,
        /// Line rectangle (top edge is the baseline).
        rect: UiRect,
        /// Linear RGBA line color.
        color: [f32; 4],
        /// Optional clip rectangle.
        clip: Option<UiRect>,
    },
}

#[derive(Clone, Debug, Default)]
/// Render-agnostic list of paint commands for one frame.
pub struct UiDrawList {
    /// Paint commands in z order.
    pub commands: Vec<UiDrawCommand>,
}

impl UiDrawList {
    /// Number of commands in the list.
    pub fn command_count(&self) -> usize {
        self.commands.len()
    }

    /// Sorts commands by layout z order after widget paint commands have been
    /// appended. This keeps floating windows and their child text above or
    /// below other roots consistently.
    pub fn sort_by_z(&mut self, world: &World) {
        let Some(computed) = world.get_component_store::<UiComputed>() else {
            return;
        };
        self.commands.sort_by_key(|command| {
            let entity = command.entity();
            let z = computed
                .get_component(entity.index)
                .map_or(0, |computed| computed.z_index);
            (z, entity.index)
        });
    }
}

impl UiDrawCommand {
    /// Entity that owns this paint command.
    pub fn entity(&self) -> Entity {
        match self {
            Self::Shadow { entity, .. }
            | Self::Rect { entity, .. }
            | Self::Border { entity, .. }
            | Self::Text { entity, .. }
            | Self::Image { entity, .. }
            | Self::Line { entity, .. } => *entity,
        }
    }
}

/// Builds a sorted draw list. Commands are ordered by the layout z index, so
/// parents paint before children and later roots paint on top.
pub fn build_draw_list(world: &World, list: &mut UiDrawList) {
    list.commands.clear();
    let Some(computed) = world.get_component_store::<UiComputed>() else {
        return;
    };
    let nodes = world.get_component_store::<UiNode>();
    let styles = world.get_component_store::<UiResolvedStyle>();
    let texts = world.get_component_store::<UiText>();
    let images = world.get_component_store::<UiImage>();
    let widgets = world.get_component_store::<UiWidget>();
    let themes = world.get_resource::<crate::style::UiThemes>();
    let focused = world
        .get_resource::<UiFocusState>()
        .and_then(|state| state.focused);

    let mut entities: Vec<(i32, usize, Entity)> = world
        .entities()
        .filter_map(|entity| {
            let computed = computed.get_component(entity.index)?;
            computed
                .visible
                .then_some((computed.z_index, entity.index, entity))
        })
        .collect();
    entities.sort_unstable_by_key(|(z, index, _)| (*z, *index));

    for (_, _, entity) in entities {
        let Some(computed) = computed.get_component(entity.index) else {
            continue;
        };
        let Some(style) = styles
            .as_ref()
            .and_then(|store| store.get_component(entity.index))
        else {
            continue;
        };
        let clip = computed.clip;

        if let Some(shadow) = &style.shadow
            && (shadow.blur > 0.0 || shadow.spread > 0.0)
        {
            list.commands.push(UiDrawCommand::Shadow {
                entity,
                rect: computed.rect,
                color: shadow.color,
                offset: shadow.offset,
                blur: shadow.blur,
                spread: shadow.spread,
                radius: corners(style.radius),
                clip,
            });
        }
        if let Some(color) = style.background {
            list.commands.push(UiDrawCommand::Rect {
                entity,
                rect: computed.rect,
                color: apply_opacity(color, style.opacity),
                radius: corners(style.radius),
                clip,
            });
        }
        if let Some(border) = &style.border {
            list.commands.push(UiDrawCommand::Border {
                entity,
                rect: computed.rect,
                width: border.width,
                color: apply_opacity(border.color, style.opacity),
                radius: corners(style.radius),
                clip,
            });
        }
        if let Some(text) = texts
            .as_ref()
            .and_then(|store| store.get_component(entity.index))
            && let Some(style) = &style.text
        {
            let text_clip = Some(match clip {
                Some(clip) => clip.intersect(computed.content).unwrap_or(UiRect::ZERO),
                None => computed.content,
            });
            if text_clip.is_some_and(|clip| clip.is_empty()) {
                continue;
            }
            let mut text_rect = computed.content;
            let mut caret = None;
            let mut selection = None;
            if let Some(widget) = widgets
                .as_ref()
                .and_then(|store| store.get_component(entity.index))
                && matches!(widget.spec, UiWidgetSpec::TextBox { .. })
            {
                if focused == Some(entity) {
                    caret = Some(widget.cursor);
                    if widget.cursor != widget.anchor {
                        selection = Some((
                            widget.cursor.min(widget.anchor),
                            widget.cursor.max(widget.anchor),
                        ));
                    }
                }
                text_rect.x -= widget.scroll_x.round();
                text_rect.y -= widget.scroll_y.round();
            }
            let mut aligned_style = style.clone();
            let layout = world
                .get_component_store::<UiLayout>()
                .and_then(|store| store.get_component(entity.index).cloned())
                .unwrap_or_default();
            let (inherited_horizontal, inherited_vertical) = inherited_text_align(&layout);
            if aligned_style.align == UiTextAlign::Auto {
                aligned_style.align = inherited_horizontal;
            }
            if aligned_style.vertical_align == UiTextAlign::Auto {
                aligned_style.vertical_align = widget_default_vertical_align(
                    widgets
                        .as_ref()
                        .and_then(|store| store.get_component(entity.index)),
                )
                .unwrap_or(inherited_vertical);
            }
            list.commands.push(UiDrawCommand::Text {
                entity,
                rect: text_rect,
                text: text.value.clone(),
                style: aligned_style,
                clip: text_clip,
                caret,
                selection,
            });
        }
        if let Some(widget) = widgets
            .as_ref()
            .and_then(|store| store.get_component(entity.index))
            && let UiWidgetSpec::TextBox {
                value, placeholder, ..
            } = &widget.spec
            && value.is_empty()
            && !placeholder.is_empty()
            && focused != Some(entity)
            && let Some(text_style) = &style.text
        {
            let text_clip = Some(match clip {
                Some(clip) => clip.intersect(computed.content).unwrap_or(UiRect::ZERO),
                None => computed.content,
            });
            if text_clip.is_none_or(|clip| !clip.is_empty()) {
                let mut placeholder_style = text_style.clone();
                let muted = themes
                    .as_ref()
                    .and_then(|themes| themes.active.color("text_muted"))
                    .unwrap_or([0.60, 0.64, 0.74, 1.0]);
                placeholder_style.color = [muted[0], muted[1], muted[2], muted[3] * style.opacity];
                let layout = world
                    .get_component_store::<UiLayout>()
                    .and_then(|store| store.get_component(entity.index).cloned())
                    .unwrap_or_default();
                let (inherited_horizontal, inherited_vertical) = inherited_text_align(&layout);
                if placeholder_style.align == UiTextAlign::Auto {
                    placeholder_style.align = inherited_horizontal;
                }
                if placeholder_style.vertical_align == UiTextAlign::Auto {
                    placeholder_style.vertical_align =
                        widget_default_vertical_align(Some(widget)).unwrap_or(inherited_vertical);
                }
                list.commands.push(UiDrawCommand::Text {
                    entity,
                    rect: computed.content,
                    text: placeholder.clone(),
                    style: placeholder_style,
                    clip: text_clip,
                    caret: None,
                    selection: None,
                });
            }
        }
        if let Some(image) = images
            .as_ref()
            .and_then(|store| store.get_component(entity.index))
            && let Some(style) = &style.image
        {
            list.commands.push(UiDrawCommand::Image {
                entity,
                rect: computed.rect,
                texture: image.texture.clone(),
                tint: apply_opacity(style.tint, style_opacity(world, entity)),
                uv: style.uv,
                nine_slice: style.nine_slice,
                clip,
            });
        }

        // Nodes with children but no own content still benefit from a debug
        // outline when selected; selection belongs to the editor, so nothing
        // extra is emitted here.
        let _ = nodes;
    }
}

const SCROLLBAR_MARGIN: f32 = 2.0;
const SCROLLBAR_WIDTH: f32 = 6.0;
const SCROLLBAR_MIN_THUMB: f32 = 24.0;

/// Appends vertical scrollbar track and thumb quads for every visible scroll
/// container whose content overflows its viewport.
///
/// The commands paint above the scroll container's own descendants by borrowing
/// the topmost descendant entity for z-ordering and root-view transforms while
/// keeping the scrollbar geometry at the container's right edge.
pub(crate) fn append_scrollbar_commands(world: &World, list: &mut UiDrawList) {
    let Some(computed_store) = world.get_component_store::<UiComputed>() else {
        return;
    };
    let Some(scrolls) = world.get_component_store::<UiScroll>() else {
        return;
    };
    let Some(nodes) = world.get_component_store::<UiNode>() else {
        return;
    };
    let styles = world.get_component_store::<UiResolvedStyle>();
    let themes = world.get_resource::<crate::style::UiThemes>();
    let track_rgb = themes
        .as_ref()
        .and_then(|themes| themes.active.color("border"))
        .unwrap_or([0.22, 0.25, 0.33, 1.0]);
    let thumb_rgb = themes
        .as_ref()
        .and_then(|themes| themes.active.color("text_muted"))
        .unwrap_or([0.60, 0.64, 0.74, 1.0]);
    let track_color = [track_rgb[0], track_rgb[1], track_rgb[2], 0.35];
    let thumb_color = [thumb_rgb[0], thumb_rgb[1], thumb_rgb[2], 0.75];

    let mut containers: Vec<Entity> = world
        .entities()
        .filter_map(|entity| {
            scrolls.get_component(entity.index)?;
            computed_store
                .get_component(entity.index)
                .is_some_and(|computed| computed.visible)
                .then_some(entity)
        })
        .collect();
    containers.sort_unstable_by_key(|entity| entity.index);

    for entity in containers {
        let Some(scroll) = scrolls.get_component(entity.index).copied() else {
            continue;
        };
        if scroll.content_size.height <= scroll.viewport_size.height + 0.5 {
            continue;
        }
        let Some(computed) = computed_store.get_component(entity.index).copied() else {
            continue;
        };
        let border = styles
            .as_ref()
            .and_then(|store| store.get_component(entity.index))
            .and_then(|style| style.border.as_ref())
            .map_or(0.0, |border| border.width);
        let rect = computed.rect;
        let track_x = rect.x + rect.width - border - SCROLLBAR_MARGIN - SCROLLBAR_WIDTH;
        let track_y = rect.y + border + SCROLLBAR_MARGIN;
        let track_height = rect.height - border * 2.0 - SCROLLBAR_MARGIN * 2.0;
        if track_x < rect.x + border || track_height < SCROLLBAR_MIN_THUMB {
            continue;
        }
        let own_clip = UiRect::new(
            rect.x + border,
            rect.y + border,
            (rect.width - border * 2.0).max(0.0),
            (rect.height - border * 2.0).max(0.0),
        );
        let clip = match computed.clip {
            Some(parent_clip) => parent_clip.intersect(own_clip).unwrap_or(UiRect::ZERO),
            None => own_clip,
        };
        if clip.is_empty() {
            continue;
        }
        let viewport_height = scroll.viewport_size.height.max(1.0);
        let content_height = scroll.content_size.height.max(viewport_height);
        let thumb_height = (track_height * (viewport_height / content_height))
            .clamp(SCROLLBAR_MIN_THUMB.min(track_height), track_height);
        let max_offset = scroll.max_offset().y.max(0.0);
        let progress = if max_offset > 0.0 {
            (scroll.offset.y / max_offset).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let thumb_y = track_y + (track_height - thumb_height) * progress;
        let paint_entity = topmost_visible_descendant(entity, &computed_store, &nodes);
        let opacity = style_opacity(world, entity);
        list.commands.push(UiDrawCommand::Rect {
            entity: paint_entity,
            rect: UiRect::new(track_x, track_y, SCROLLBAR_WIDTH, track_height),
            color: apply_opacity(track_color, opacity),
            radius: [SCROLLBAR_WIDTH * 0.5; 4],
            clip: Some(clip),
        });
        list.commands.push(UiDrawCommand::Rect {
            entity: paint_entity,
            rect: UiRect::new(track_x, thumb_y, SCROLLBAR_WIDTH, thumb_height),
            color: apply_opacity(thumb_color, opacity),
            radius: [SCROLLBAR_WIDTH * 0.5; 4],
            clip: Some(clip),
        });
    }
}

fn topmost_visible_descendant(
    root: Entity,
    computed: &ignit_ecs::ComponentStore<UiComputed>,
    nodes: &ignit_ecs::ComponentStore<UiNode>,
) -> Entity {
    let mut best = root;
    let mut best_key = computed
        .get_component(root.index)
        .map(|computed| (computed.z_index, root.index))
        .unwrap_or((i32::MIN, 0));
    let mut stack = vec![root];
    while let Some(entity) = stack.pop() {
        if let Some(node) = nodes.get_component(entity.index) {
            stack.extend(node.children.iter().copied());
        }
        let Some(computed) = computed.get_component(entity.index) else {
            continue;
        };
        if !computed.visible {
            continue;
        }
        let key = (computed.z_index, entity.index);
        if key > best_key {
            best = entity;
            best_key = key;
        }
    }
    best
}

fn style_opacity(world: &World, entity: Entity) -> f32 {
    world
        .get_component_store::<UiResolvedStyle>()
        .and_then(|store| store.get_component(entity.index).map(|style| style.opacity))
        .unwrap_or(1.0)
}

fn apply_opacity(mut color: [f32; 4], opacity: f32) -> [f32; 4] {
    color[3] *= opacity.clamp(0.0, 1.0);
    color
}

fn corners(corners: crate::style::UiCorners) -> [f32; 4] {
    [
        corners.top_left,
        corners.top_right,
        corners.bottom_right,
        corners.bottom_left,
    ]
}

fn inherited_text_align(layout: &UiLayout) -> (UiTextAlign, UiTextAlign) {
    match layout.direction {
        UiFlexDirection::Row | UiFlexDirection::RowReverse => (
            justify_text_align(layout.justify_content),
            align_text_align(layout.align_items),
        ),
        UiFlexDirection::Column | UiFlexDirection::ColumnReverse => (
            align_text_align(layout.align_items),
            justify_text_align(layout.justify_content),
        ),
    }
}

fn align_text_align(align: UiAlign) -> UiTextAlign {
    match align {
        UiAlign::Start | UiAlign::FlexStart | UiAlign::Stretch | UiAlign::Baseline => {
            UiTextAlign::Start
        }
        UiAlign::Center => UiTextAlign::Center,
        UiAlign::End | UiAlign::FlexEnd => UiTextAlign::End,
    }
}

fn justify_text_align(justify: UiJustify) -> UiTextAlign {
    match justify {
        UiJustify::Start
        | UiJustify::SpaceBetween
        | UiJustify::SpaceAround
        | UiJustify::SpaceEvenly => UiTextAlign::Start,
        UiJustify::Center => UiTextAlign::Center,
        UiJustify::End => UiTextAlign::End,
    }
}

fn widget_default_vertical_align(widget: Option<&UiWidget>) -> Option<UiTextAlign> {
    match &widget?.spec {
        UiWidgetSpec::TextBox {
            multiline: false, ..
        }
        | UiWidgetSpec::Button { .. }
        | UiWidgetSpec::Collapsible { .. } => Some(UiTextAlign::Center),
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, Default)]
/// Statistics from the most recent UI update.
pub struct UiStats {
    /// Number of laid-out UI nodes.
    pub nodes: usize,
    /// Number of UI roots.
    pub roots: usize,
    /// Number of emitted draw commands.
    pub draw_commands: usize,
    /// Time spent in layout, in milliseconds.
    pub layout_ms: f32,
    /// Time spent resolving styles, in milliseconds.
    pub style_ms: f32,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::{UiDocument, UiDocumentNode};
    use crate::style::{UiStyle, UiTextStyle};

    #[test]
    fn column_layout_derives_horizontal_and_vertical_text_alignment() {
        let mut layout = UiLayout::column();
        layout.align_items = UiAlign::Center;
        layout.justify_content = UiJustify::End;
        assert_eq!(
            inherited_text_align(&layout),
            (UiTextAlign::Center, UiTextAlign::End)
        );
    }

    #[test]
    fn row_layout_maps_justify_to_horizontal_and_align_to_vertical() {
        let mut layout = UiLayout::row();
        layout.justify_content = UiJustify::Center;
        layout.align_items = UiAlign::FlexEnd;
        assert_eq!(
            inherited_text_align(&layout),
            (UiTextAlign::Center, UiTextAlign::End)
        );
    }

    #[test]
    fn centered_button_text_resolves_without_manual_offsets() {
        let mut world = World::new();
        crate::init(&mut world);
        let document = UiDocument {
            version: crate::UI_DOCUMENT_VERSION,
            roots: vec![
                UiDocumentNode::new("screen")
                    .layout(UiLayout {
                        width: crate::UiDimension::Length(200.0),
                        height: crate::UiDimension::Length(100.0),
                        ..Default::default()
                    })
                    .child(
                        UiDocumentNode::new("button")
                            .layout(UiLayout {
                                width: crate::UiDimension::Length(120.0),
                                height: crate::UiDimension::Length(32.0),
                                justify_content: UiJustify::Center,
                                align_items: UiAlign::Center,
                                ..Default::default()
                            })
                            .text("Open")
                            .style(UiStyle::default().padding_text(UiTextStyle::default())),
                    ),
            ],
        };
        crate::spawn_document(&mut world, &document, None).unwrap();
        let mut measure = crate::UiFallbackTextMeasure;
        crate::update(&mut world, &mut measure);
        let mut list = UiDrawList::default();
        build_draw_list(&world, &mut list);
        let text = list
            .commands
            .iter()
            .find_map(|command| match command {
                UiDrawCommand::Text { style, .. } => Some(style),
                _ => None,
            })
            .expect("text draw command");
        assert_eq!(text.align, UiTextAlign::Center);
        assert_eq!(text.vertical_align, UiTextAlign::Center);
    }

    #[test]
    fn empty_unfocused_text_box_paints_placeholder_and_focus_hides_it() {
        let mut world = World::new();
        crate::init(&mut world);
        let document = UiDocument {
            version: crate::UI_DOCUMENT_VERSION,
            roots: vec![
                UiDocumentNode::new("screen")
                    .layout(UiLayout {
                        width: crate::UiDimension::Length(200.0),
                        height: crate::UiDimension::Length(40.0),
                        ..Default::default()
                    })
                    .child(
                        UiDocumentNode::new("search")
                            .layout(UiLayout {
                                width: crate::UiDimension::Length(180.0),
                                height: crate::UiDimension::Length(28.0),
                                ..Default::default()
                            })
                            .widget(UiWidgetSpec::TextBox {
                                value: String::new(),
                                placeholder: "Type to search…".into(),
                                multiline: false,
                                numeric: false,
                                drag_step: None,
                                drag_min: None,
                                drag_max: None,
                                drag_integer: false,
                                read_only: false,
                            })
                            .focusable()
                            .style(UiStyle::default().padding_text(UiTextStyle {
                                size: 12.0,
                                ..Default::default()
                            })),
                    ),
            ],
        };
        crate::spawn_document(&mut world, &document, None).unwrap();
        let mut measure = crate::UiFallbackTextMeasure;
        crate::update(&mut world, &mut measure);
        let mut list = UiDrawList::default();
        build_draw_list(&world, &mut list);
        let placeholder = list
            .commands
            .iter()
            .find_map(|command| match command {
                UiDrawCommand::Text { text, style, .. } if text == "Type to search…" => {
                    Some(style)
                }
                _ => None,
            })
            .expect("placeholder draw command");
        assert_eq!(placeholder.color, [0.60, 0.64, 0.74, 1.0]);

        let search = world
            .get_resource::<crate::UiForest>()
            .unwrap()
            .find(&"search".into())
            .unwrap();
        crate::focus_entity(&mut world, search);
        crate::update(&mut world, &mut measure);
        list.commands.clear();
        build_draw_list(&world, &mut list);
        assert!(!list.commands.iter().any(
            |command| matches!(command, UiDrawCommand::Text { text, .. } if text == "Type to search…")
        ));
    }
}
