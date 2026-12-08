//! Pipeline overview panel.
//!
//! Shows every render stage as a live tile sampled from the renderer's stage
//! atlas, with per-stage GPU timings, channel isolation, and drill-in to the
//! fullscreen debug view.

use ignit_app::RenderSettings;
use ignit_ecs::{Entity, World};
use ignit_ecs_bridge::{
    FrameTimings, STAGE_GPU_AA, STAGE_GPU_GBUFFER, STAGE_GPU_LIGHT_CULLING, STAGE_GPU_SCENE_TOTAL,
    STAGE_GPU_SHADOW, STAGE_GPU_VOLUMETRICS, ShadowCubeFaceCount, ShadowLayerCount,
    VolumetricSettings,
};
use ignit_renderer::{AntiAliasing, BLOOM_MIP_LEVELS, DebugChannel, DebugView};
use ignit_ui::{
    DEBUG_VIEW_ATLAS_TEXTURE, UiAction, UiBorder, UiColor, UiDimension, UiDocumentNode, UiEvent,
    UiImage, UiImageStyle, UiLayout, UiStyle, UiTextStyle, UiTextWrap, UiWidgetSpec,
};

use crate::state::{DebugMessage, PanelId};

pub(super) const WINDOW_ID: &str = "debug_pipeline_window";

const SELECT_ACTION: &str = "debug_pipeline_select";
const HIDE_ACTION: &str = "debug_pipeline_hide";
const TILE_WIDTH: f32 = 160.0;
const TILE_HEIGHT: f32 = 90.0;
const TILE_GAP: f32 = 8.0;
const ROW_HEIGHT: f32 = 24.0;
const RADIO_HEIGHT: f32 = 26.0;
const LABEL_WIDTH: f32 = 120.0;

pub(super) fn build(world: &World) -> UiDocumentNode {
    let settings = render_settings(world);
    let channel_index = settings.debug_channel.index();
    let layer_max = layer_limit(world);
    let mut content = UiDocumentNode::new("debug_pipeline_scroll").layout(
        UiLayout::column()
            .absolute()
            .inset(ignit_ui::UiEdges {
                left: UiDimension::Length(8.0),
                right: UiDimension::Length(8.0),
                top: UiDimension::Length(34.0),
                bottom: UiDimension::Length(8.0),
            })
            .gap(6.0),
    );
    content = content.scroll();

    content = content.child(heading("Render stages"));
    content = content.child(note(
        "Live tiles of every buffer the renderer can inspect. Click a tile to view it fullscreen.",
    ));

    for row in 0..DebugView::TILES.len().div_ceil(4) {
        let mut row_node = UiDocumentNode::new(format!("debug_pipeline_row_{row}")).layout(
            UiLayout::row()
                .width_full()
                .gap(TILE_GAP)
                .align_items(ignit_ui::UiAlign::Start)
                .shrink(0.0),
        );
        for index in row * 4..(row * 4 + 4).min(DebugView::TILES.len()) {
            let stage = DebugView::TILES[index];
            row_node = row_node.child(tile(stage, index));
        }
        content = content.child(row_node);
    }

    content = content.child(heading("Inspection"));
    content = content.child(dropdown(
        "debug_pipeline_view",
        &DebugView::ALL
            .iter()
            .map(|view| view.label())
            .collect::<Vec<_>>(),
        DebugView::ALL
            .iter()
            .position(|view| *view == settings.debug_view)
            .unwrap_or(0),
    ));
    content = content.child(labelled_radio_row(
        "Channel",
        "debug_pipeline_channel",
        &DebugChannel::ALL
            .iter()
            .map(|channel| channel.label())
            .collect::<Vec<_>>(),
        channel_index,
    ));
    content = content.child(slider(
        "Exposure",
        "debug_pipeline_exposure",
        0.0,
        4.0,
        settings.debug_exposure,
    ));
    content = content.child(note(
        "Exposure curves HDR stages before they reach the LDR tiles. 0 shows raw clipped values.",
    ));
    content = content.child(slider(
        "Bloom mip",
        "debug_pipeline_bloom_mip",
        0.0,
        (BLOOM_MIP_LEVELS - 1) as f32,
        settings.debug_bloom_mip as f32,
    ));
    content = content.child(slider(
        "Volume slice",
        "debug_pipeline_volume_slice",
        0.0,
        63.0,
        settings.debug_volume_slice as f32,
    ));
    content = content.child(note(
        "Slices run from the camera outward and are clamped to the active froxel grid.",
    ));
    content = content.child(slider(
        "Shadow layer",
        "debug_pipeline_layer",
        0.0,
        layer_max as f32,
        settings.debug_shadow_layer.min(layer_max) as f32,
    ));
    content = content.child(note_with_id(
        "debug_pipeline_status",
        &status_text(world, &settings),
    ));

    UiDocumentNode::new(WINDOW_ID)
        .layout(
            UiLayout::column()
                .width(700.0)
                .height(640.0)
                .absolute()
                .inset(ignit_ui::UiEdges {
                    left: UiDimension::Length(60.0),
                    right: ignit_ui::UiDimension::Auto,
                    top: UiDimension::Length(70.0),
                    bottom: ignit_ui::UiDimension::Auto,
                }),
        )
        .widget(UiWidgetSpec::FloatingWindow {
            title: "Pipeline".into(),
            open: true,
        })
        .style(UiStyle::default().class("panel").padding_text(UiTextStyle {
            size: 12.0,
            ..Default::default()
        }))
        .child(content)
        .child(super::close_button(
            "debug_pipeline_close",
            "debug_pipeline_hide",
        ))
}

pub(super) fn handle_event(world: &mut World, event: &UiEvent) -> bool {
    match event {
        UiEvent::ValueChanged { id, value, .. } => match id.as_str() {
            "debug_pipeline_view" => parse_index(value)
                .and_then(|index| DebugView::ALL.get(index).copied())
                .map(DebugMessage::SetDebugView),
            "debug_pipeline_channel" => parse_index(value)
                .and_then(|index| DebugChannel::ALL.get(index).copied())
                .map(DebugMessage::SetDebugChannel),
            "debug_pipeline_exposure" => parse_f32(value).map(DebugMessage::SetDebugExposure),
            "debug_pipeline_bloom_mip" => {
                parse_f32(value).map(|mip| DebugMessage::SetDebugBloomMip(mip.round() as u32))
            }
            "debug_pipeline_volume_slice" => parse_f32(value)
                .map(|slice| DebugMessage::SetDebugVolumeSlice(slice.round() as u32)),
            "debug_pipeline_layer" => parse_f32(value)
                .map(|layer| DebugMessage::SetDebugShadowLayer(layer.round() as u32)),
            _ => None,
        }
        .map(|message| {
            crate::handle_debug_message_world(message, world);
            true
        })
        .unwrap_or(false),
        UiEvent::Action { action, .. } if action.name == SELECT_ACTION => {
            if let Some(stage) = action.payload.as_deref().and_then(|label| {
                DebugView::ALL
                    .into_iter()
                    .find(|view| view.label() == label)
            }) {
                crate::handle_debug_message_world(DebugMessage::SetDebugView(stage), world);
            }
            true
        }
        UiEvent::Action { action, .. } if action.name == HIDE_ACTION => {
            crate::handle_debug_message_world(
                DebugMessage::HideNextPanel(PanelId::Pipeline),
                world,
            );
            true
        }
        _ => false,
    }
}

pub(super) fn refresh(world: &mut World) {
    let settings = render_settings(world);
    let view_index = DebugView::ALL
        .iter()
        .position(|view| *view == settings.debug_view)
        .unwrap_or(0);
    // Sync rather than poll: the Rendering panel and the stage tiles also
    // change the fullscreen selection, so a stale widget must follow the
    // settings instead of writing its old value back.
    let view_labels = DebugView::ALL
        .iter()
        .map(|view| view.label())
        .collect::<Vec<_>>();
    super::rendering::sync_dropdown(world, "debug_pipeline_view", &view_labels, view_index);
    super::rendering::set_radio(
        world,
        "debug_pipeline_channel",
        settings.debug_channel.index(),
    );
    super::rendering::sync_slider(
        world,
        "debug_pipeline_exposure",
        "Exposure",
        settings.debug_exposure,
        2,
        "",
    );
    super::rendering::sync_slider(
        world,
        "debug_pipeline_bloom_mip",
        "Bloom mip",
        settings.debug_bloom_mip as f32,
        0,
        "",
    );
    super::rendering::sync_slider(
        world,
        "debug_pipeline_volume_slice",
        "Volume slice",
        settings.debug_volume_slice as f32,
        0,
        "",
    );
    let layer_max = layer_limit(world);
    super::rendering::set_slider_max(world, "debug_pipeline_layer", layer_max as f32);
    super::rendering::sync_slider(
        world,
        "debug_pipeline_layer",
        "Shadow layer",
        settings.debug_shadow_layer.min(layer_max) as f32,
        0,
        "",
    );

    let gpu_ms = {
        let timings = world.get_resource::<FrameTimings>();
        DebugView::TILES
            .iter()
            .map(|stage| {
                gpu_stage_index(*stage)
                    .and_then(|stage_index| {
                        timings
                            .as_ref()
                            .and_then(|timings| timings.samples().get(stage_index))
                    })
                    .map(|sample| sample.last_ms)
                    .filter(|ms| *ms > 0.0)
            })
            .collect::<Vec<_>>()
    };
    for (index, stage) in DebugView::TILES.iter().enumerate() {
        let available = stage_available(world, &settings, *stage);
        set_tile_state(world, index, available, *stage == settings.debug_view);
        let label = match gpu_ms[index] {
            Some(ms) => format!("{} {ms:.2} ms", stage.short_label()),
            None => stage.short_label().to_string(),
        };
        super::set_text(world, &format!("debug_pipeline_tile_{index}_label"), label);
    }
    super::set_text(
        world,
        "debug_pipeline_status",
        status_text(world, &settings),
    );
}

fn tile(stage: DebugView, index: usize) -> UiDocumentNode {
    let select = || UiAction::new(SELECT_ACTION).payload(stage.label());
    let fill = || {
        UiLayout::default().absolute().inset(ignit_ui::UiEdges {
            left: UiDimension::Length(0.0),
            right: UiDimension::Length(0.0),
            top: UiDimension::Length(0.0),
            bottom: UiDimension::Length(0.0),
        })
    };
    // The image paints after a host border, so the selection outline is a
    // separate sibling layered on top of it.
    let image = UiDocumentNode::new(format!("debug_pipeline_tile_{index}_image"))
        .layout(fill())
        .image(UiImage::new(DEBUG_VIEW_ATLAS_TEXTURE))
        .action(select())
        .focusable()
        .style(
            UiStyle::default()
                .background(UiColor::rgba([0.02, 0.02, 0.03, 1.0]))
                .image(UiImageStyle {
                    uv: stage.tile_uv().unwrap_or([0.0, 0.0, 1.0, 1.0]),
                    ..Default::default()
                }),
        );
    let outline = UiDocumentNode::new(format!("debug_pipeline_tile_{index}_outline"))
        .layout(fill())
        .style(
            UiStyle::default()
                .border(UiBorder {
                    width: 2.0,
                    color: UiColor::rgba([0.35, 0.75, 1.0, 0.95]),
                })
                .visible(false),
        );
    UiDocumentNode::new(format!("debug_pipeline_tile_{index}"))
        .layout(UiLayout::column().width(TILE_WIDTH).gap(2.0).shrink(0.0))
        .action(select())
        .child(
            UiDocumentNode::new(format!("debug_pipeline_tile_{index}_frame"))
                .layout(
                    UiLayout::default()
                        .size(TILE_WIDTH, TILE_HEIGHT)
                        .shrink(0.0),
                )
                .child(image)
                .child(outline),
        )
        .child(
            UiDocumentNode::new(format!("debug_pipeline_tile_{index}_label"))
                .layout(UiLayout::default().width_full().height(16.0).shrink(0.0))
                .text(stage.short_label())
                .action(select())
                .style(UiStyle::default().padding_text(tile_label_style())),
        )
}

/// Dims unavailable stages and outlines the fullscreen selection.
fn set_tile_state(world: &mut World, index: usize, available: bool, selected: bool) {
    let id = format!("debug_pipeline_tile_{index}_image");
    if let Some(entity) = find(world, &id) {
        let current = world
            .get_component_store::<UiStyle>()
            .and_then(|store| store.get_component(entity.index).cloned())
            .unwrap_or_default();
        let mut style = current.clone();
        style.opacity = Some(if available { 1.0 } else { 0.25 });
        if style != current {
            let _ = world.attach_component(&entity, style);
            super::mark_dirty(world, entity, ignit_ui::UiDirty::PAINT);
        }
    }
    super::set_visible_by_id(
        world,
        &format!("debug_pipeline_tile_{index}_outline"),
        selected,
    );
}

fn render_settings(world: &World) -> RenderSettings {
    world
        .get_resource::<RenderSettings>()
        .map(|settings| *settings)
        .unwrap_or_default()
}

fn stage_available(world: &World, settings: &RenderSettings, stage: DebugView) -> bool {
    match stage {
        DebugView::Off => false,
        DebugView::GbufferAlbedo
        | DebugView::GbufferNormal
        | DebugView::GbufferMaterial
        | DebugView::GbufferEmissive
        | DebugView::LightGrid => settings.deferred_enabled,
        DebugView::Bloom => settings.bloom_enabled && settings.bloom_intensity > 0.0,
        DebugView::Glare => {
            settings.bloom_enabled && settings.bloom_intensity > 0.0 && settings.light_glare
        }
        DebugView::Volumetrics => world
            .get_resource::<VolumetricSettings>()
            .is_some_and(|settings| settings.enabled),
        DebugView::ShadowMap => world
            .get_resource::<ShadowLayerCount>()
            .is_some_and(|count| count.0 > 0),
        DebugView::PointShadowMap => world
            .get_resource::<ShadowCubeFaceCount>()
            .is_some_and(|count| count.0 > 0),
        DebugView::TaaColor | DebugView::TaaHistory => settings.anti_aliasing == AntiAliasing::Taa,
        DebugView::SmaaEdges | DebugView::SmaaBlend => settings.anti_aliasing == AntiAliasing::Smaa,
        DebugView::SceneColor | DebugView::Depth => true,
    }
}

fn status_text(world: &World, settings: &RenderSettings) -> String {
    let mut unavailable = DebugView::TILES
        .into_iter()
        .filter(|stage| !stage_available(world, settings, *stage))
        .map(|stage| stage.short_label())
        .collect::<Vec<_>>();
    if unavailable.is_empty() {
        return "Every stage is available this frame.".to_string();
    }
    unavailable.sort_unstable();
    unavailable.dedup();
    format!("Unavailable: {}.", unavailable.join(", "))
}

fn gpu_stage_index(stage: DebugView) -> Option<usize> {
    match stage {
        DebugView::SceneColor => Some(STAGE_GPU_SCENE_TOTAL),
        DebugView::Depth
        | DebugView::GbufferAlbedo
        | DebugView::GbufferNormal
        | DebugView::GbufferMaterial
        | DebugView::GbufferEmissive => Some(STAGE_GPU_GBUFFER),
        DebugView::LightGrid => Some(STAGE_GPU_LIGHT_CULLING),
        DebugView::Bloom | DebugView::Glare => None,
        DebugView::Volumetrics => Some(STAGE_GPU_VOLUMETRICS),
        DebugView::ShadowMap | DebugView::PointShadowMap => Some(STAGE_GPU_SHADOW),
        DebugView::TaaColor | DebugView::TaaHistory => Some(STAGE_GPU_AA),
        DebugView::SmaaEdges | DebugView::SmaaBlend => Some(STAGE_GPU_AA),
        DebugView::Off => None,
    }
}

fn layer_limit(world: &World) -> u32 {
    let layers = world
        .get_resource::<ShadowLayerCount>()
        .map_or(1, |count| count.0);
    let faces = world
        .get_resource::<ShadowCubeFaceCount>()
        .map_or(1, |count| count.0);
    layers.max(faces).max(1) - 1
}

fn heading(text: &str) -> UiDocumentNode {
    UiDocumentNode::new(format!("debug_pipeline_heading_{}", note_id(text)))
        .text(text)
        .style(UiStyle::default().padding_text(UiTextStyle {
            size: 13.0,
            weight: 600,
            ..Default::default()
        }))
}

fn note(text: &str) -> UiDocumentNode {
    note_with_id(&format!("debug_pipeline_note_{}", note_id(text)), text)
}

fn note_with_id(id: &str, text: &str) -> UiDocumentNode {
    UiDocumentNode::new(id).text(text).style(
        UiStyle::default()
            .visible(true)
            .padding_text(note_text_style()),
    )
}

fn dropdown(id: &str, options: &[&str], selected: usize) -> UiDocumentNode {
    UiDocumentNode::new(id)
        .layout(UiLayout::row().width_full().height(38.0).shrink(0.0))
        .widget(UiWidgetSpec::Dropdown {
            options: options.iter().map(|value| (*value).to_string()).collect(),
            selected,
            open: false,
        })
        .focusable()
        .style(UiStyle::default().class("panel").padding_text(UiTextStyle {
            size: 12.0,
            wrap: UiTextWrap::NoWrap,
            ..Default::default()
        }))
}

fn slider(label: &str, id: &str, min: f32, max: f32, value: f32) -> UiDocumentNode {
    UiDocumentNode::new(format!("{id}_row"))
        .layout(
            UiLayout::row()
                .width_full()
                .height(ROW_HEIGHT)
                .gap(6.0)
                .shrink(0.0),
        )
        .child(
            UiDocumentNode::new(format!("{id}_label"))
                .layout(UiLayout::default().width(LABEL_WIDTH))
                .text(format!("{label} {}", compact(value)))
                .style(UiStyle::default().padding_text(label_text_style())),
        )
        .child(
            UiDocumentNode::new(id)
                .layout(UiLayout {
                    flex_grow: 1.0,
                    height: UiDimension::Length(22.0),
                    ..Default::default()
                })
                .widget(UiWidgetSpec::Slider { value, min, max })
                .focusable(),
        )
}

fn labelled_radio_row(label: &str, id: &str, options: &[&str], selected: usize) -> UiDocumentNode {
    UiDocumentNode::new(format!("{id}_row"))
        .layout(
            UiLayout::row()
                .width_full()
                .height(RADIO_HEIGHT)
                .gap(6.0)
                .align_items(ignit_ui::UiAlign::Center)
                .shrink(0.0),
        )
        .child(
            UiDocumentNode::new(format!("{id}_label"))
                .layout(UiLayout::default().width(LABEL_WIDTH))
                .text(label)
                .style(UiStyle::default().padding_text(label_text_style())),
        )
        .child(
            UiDocumentNode::new(id)
                .layout(UiLayout {
                    flex_grow: 1.0,
                    height: UiDimension::Length(22.0),
                    ..Default::default()
                })
                .widget(UiWidgetSpec::RadioGroup {
                    options: options.iter().map(|value| (*value).to_string()).collect(),
                    selected,
                    horizontal: true,
                })
                .focusable()
                .style(UiStyle::default().padding_text(label_text_style())),
        )
}

fn label_text_style() -> UiTextStyle {
    UiTextStyle {
        size: 12.0,
        wrap: UiTextWrap::NoWrap,
        ..Default::default()
    }
}

fn tile_label_style() -> UiTextStyle {
    UiTextStyle {
        size: 10.0,
        wrap: UiTextWrap::NoWrap,
        ..Default::default()
    }
}

fn note_text_style() -> UiTextStyle {
    UiTextStyle {
        size: 10.0,
        color: UiColor::token("text_muted"),
        ..Default::default()
    }
}

fn compact(value: f32) -> String {
    if (value - value.round()).abs() < 0.005 {
        format!("{value:.0}")
    } else {
        format!("{value:.2}")
    }
}

fn note_id(text: &str) -> String {
    text.chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() {
                character.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .collect()
}

fn parse_index(value: &str) -> Option<usize> {
    value.parse().ok()
}

fn parse_f32(value: &str) -> Option<f32> {
    value.parse().ok()
}

fn find(world: &World, id: &str) -> Option<Entity> {
    world
        .get_resource::<ignit_ui::UiForest>()
        .and_then(|forest| forest.find(&id.into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_stage_has_a_gpu_stage_or_is_explicitly_untimed() {
        for stage in DebugView::TILES {
            if matches!(stage, DebugView::Bloom | DebugView::Glare) {
                assert!(gpu_stage_index(stage).is_none());
            } else {
                assert!(gpu_stage_index(stage).is_some(), "{}", stage.label());
            }
        }
    }

    #[test]
    fn tile_ids_are_stable_and_unique() {
        let mut ids = DebugView::TILES
            .iter()
            .enumerate()
            .map(|(index, _)| format!("debug_pipeline_tile_{index}_image"))
            .collect::<Vec<_>>();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), DebugView::TILES.len());
    }

    #[test]
    fn note_ids_are_unique_for_distinct_text() {
        assert_ne!(note_id("Live tiles"), note_id("Exposure curves"));
    }

    #[test]
    fn clicking_a_stage_tile_selects_the_fullscreen_view() {
        let mut world = World::new();
        world.insert_resource(crate::state::DebugUiState::new(
            winit::keyboard::KeyCode::F1,
        ));
        world.insert_resource(RenderSettings::default());
        crate::handle_debug_message_world(DebugMessage::ShowDebugUi, &mut world);
        if let Some(mut state) = world.get_resource_mut::<crate::state::DebugUiState>() {
            state.next_visible = true;
            state.next_panels = [false; crate::state::PANEL_COUNT];
            state.next_panels[PanelId::Pipeline.index()] = true;
        }
        let (root, panel) = super::super::build_document(&mut world).expect("document");
        super::super::sync_windows(&mut world);
        super::super::set_visible(&mut world, root, true);
        let mut text = ignit_ui::UiFallbackTextMeasure;
        ignit_ui::update(&mut world, &mut text);

        let entity = find(&world, "debug_pipeline_tile_1_image").expect("depth tile");
        let rect = world
            .get_component_store::<ignit_ui::UiComputed>()
            .and_then(|store| {
                store
                    .get_component(entity.index)
                    .map(|computed| computed.rect)
            })
            .expect("tile rect");
        let pointer = ignit_ui::UiPoint::new(rect.x + rect.width * 0.5, rect.y + rect.height * 0.5);
        world.insert_resource(ignit_ui::UiInputState {
            pointer,
            primary_down: true,
            primary_pressed: true,
            ..Default::default()
        });
        ignit_ui::update(&mut world, &mut text);
        let mut input = world
            .get_resource::<ignit_ui::UiInputState>()
            .expect("input")
            .clone();
        input.primary_down = false;
        input.primary_pressed = false;
        input.primary_released = true;
        world.insert_resource(input);
        ignit_ui::update(&mut world, &mut text);
        super::super::handle_events(&mut world, panel);

        // A refresh must not push a stale dropdown selection back into the
        // settings.
        super::refresh(&mut world);
        let settings = world
            .get_resource::<RenderSettings>()
            .map(|settings| *settings)
            .expect("render settings");
        assert_eq!(settings.debug_view, DebugView::Depth);
    }
}
