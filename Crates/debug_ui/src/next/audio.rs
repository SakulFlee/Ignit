//! Audio debug panel.
//!
//! Lists retained `AudioSource` entities and edits their playback through
//! `AudioEvent`s. Mixer and backend diagnostics are read-only except for the
//! master and bus volume sliders.

use ignit_audio::{
    AudioAnalysisState, AudioBusId, AudioClipHandle, AudioDiagnostics, AudioEvent, AudioInspection,
    AudioPlayRequest, AudioPlayback, AudioPlaybackState, AudioSettings, AudioSource, AudioZone,
    AudioZoneAcoustics, AudioZoneShape, AudioZoneState, AudioZoneTrigger, AudioZoneTriggerMode,
    Spectrogram,
};
use ignit_ecs::{Entity, Events, World};
use ignit_ecs_bridge::Position;
use ignit_ui::{
    UiAction, UiDimension, UiDirty, UiDocumentNode, UiEvent, UiLayout, UiStyle, UiWidget,
    UiWidgetSpec,
};

use crate::state::{DebugMessage, DebugUiState, PanelId};

use super::animation::{
    dropdown_style, note_style, row_style, set_row_style, set_slider, set_toggle, text_style,
};

pub(super) const WINDOW_ID: &str = "debug_audio_window";
const ENTITY_PREFIX: &str = "debug_audio_entity_";
const ROWS: usize = 64;
const BUS_ROWS: [AudioBusId; 5] = [
    AudioBusId::Music,
    AudioBusId::Sfx,
    AudioBusId::Ui,
    AudioBusId::Ambient,
    AudioBusId::Voice,
];
const WAVEFORM_HEADING_ID: &str = "debug_audio_waveform_heading";
const WAVEFORM_ID: &str = "debug_audio_waveform";
const SPECTROGRAM_HEADING_ID: &str = "debug_audio_spectrogram_heading";
const SPECTROGRAM_ID: &str = "debug_audio_spectrogram";
const VISUALIZATION_STATUS_ID: &str = "debug_audio_visual_status";
const ALL_BUSES: [AudioBusId; 6] = [
    AudioBusId::Master,
    AudioBusId::Music,
    AudioBusId::Sfx,
    AudioBusId::Ui,
    AudioBusId::Ambient,
    AudioBusId::Voice,
];

pub(super) fn build() -> UiDocumentNode {
    let mut left = UiDocumentNode::new("debug_audio_entities").layout(
        UiLayout::column()
            .width(200.0)
            .height_full()
            .gap(2.0)
            .shrink(0.0),
    );
    left = left.scroll();
    for index in 0..ROWS {
        left = left.child(
            UiDocumentNode::new(format!("{ENTITY_PREFIX}{index}"))
                .layout(UiLayout::default().width_full().height(20.0).shrink(0.0))
                .widget(UiWidgetSpec::Button {
                    label: String::new(),
                })
                .action(UiAction::new(format!("{ENTITY_PREFIX}{index}")))
                .focusable()
                .style(row_style(false, false)),
        );
    }

    let mut buses =
        UiDocumentNode::new("debug_audio_buses").layout(UiLayout::column().width_full().gap(2.0));
    buses = buses.child(
        UiDocumentNode::new("debug_audio_master_label")
            .text("Master")
            .style(text_style()),
    );
    buses = buses.child(
        UiDocumentNode::new("debug_audio_master")
            .layout(UiLayout::default().width_full().height(20.0))
            .widget(UiWidgetSpec::Slider {
                value: 1.0,
                min: 0.0,
                max: 1.0,
            })
            .focusable(),
    );
    for bus in BUS_ROWS {
        let id = bus.name();
        buses = buses
            .child(
                UiDocumentNode::new(format!("debug_audio_bus_label_{id}"))
                    .text(bus_label(&bus))
                    .style(text_style()),
            )
            .child(
                UiDocumentNode::new(format!("debug_audio_bus_{id}"))
                    .layout(UiLayout::default().width_full().height(20.0))
                    .widget(UiWidgetSpec::Slider {
                        value: 1.0,
                        min: 0.0,
                        max: 1.0,
                    })
                    .focusable(),
            );
    }

    let right = UiDocumentNode::new("debug_audio_right")
        .layout(UiLayout {
            flex_grow: 1.0,
            min_width: UiDimension::Length(0.0),
            ..UiLayout::column().height_full().gap(4.0)
        })
        .child(
            UiDocumentNode::new("debug_audio_selected")
                .text("No audio source")
                .style(text_style()),
        )
        .child(
            UiDocumentNode::new("debug_audio_buttons")
                .layout(
                    UiLayout::row()
                        .width_full()
                        .height(24.0)
                        .gap(8.0)
                        .shrink(0.0),
                )
                .child(
                    UiDocumentNode::new("debug_audio_play")
                        .layout(UiLayout::row().size(70.0, 22.0))
                        .widget(UiWidgetSpec::Button {
                            label: "Play".into(),
                        })
                        .action(UiAction::new("debug_audio_play"))
                        .focusable()
                        .style(ignit_ui::UiStyle::default().class("panel"))
                        .child(UiDocumentNode::new("debug_audio_play_label").text("Play")),
                )
                .child(
                    UiDocumentNode::new("debug_audio_stop")
                        .layout(UiLayout::row().size(60.0, 22.0))
                        .widget(UiWidgetSpec::Button {
                            label: "Stop".into(),
                        })
                        .action(UiAction::new("debug_audio_stop"))
                        .focusable()
                        .style(ignit_ui::UiStyle::default().class("panel"))
                        .child(UiDocumentNode::new("debug_audio_stop_label").text("Stop")),
                ),
        )
        .child(
            UiDocumentNode::new(VISUALIZATION_STATUS_ID)
                .text("No previewed or selected clip")
                .style(note_style()),
        )
        .child(
            UiDocumentNode::new(WAVEFORM_HEADING_ID)
                .text("Waveform")
                .style(note_style().visible(false)),
        )
        .child(
            UiDocumentNode::new(WAVEFORM_ID)
                .layout(UiLayout::default().width_full().height(44.0).shrink(0.0))
                .style(UiStyle::default().class("panel").radius(3.0).visible(false))
                .widget(UiWidgetSpec::Waveform {
                    minimums: Vec::new(),
                    maximums: Vec::new(),
                    range: 1.0,
                }),
        )
        .child(
            UiDocumentNode::new(SPECTROGRAM_HEADING_ID)
                .text("Spectrogram")
                .style(note_style().visible(false)),
        )
        .child(
            UiDocumentNode::new(SPECTROGRAM_ID)
                .layout(UiLayout::default().width_full().height(56.0).shrink(0.0))
                .style(UiStyle::default().class("panel").radius(3.0).visible(false))
                .widget(UiWidgetSpec::Heatmap {
                    columns: 0,
                    rows: 0,
                    values: Vec::new(),
                }),
        )
        .child(
            UiDocumentNode::new("debug_audio_volume_label")
                .text("Volume 1.00")
                .style(text_style()),
        )
        .child(
            UiDocumentNode::new("debug_audio_volume")
                .layout(UiLayout::default().width_full().height(20.0))
                .widget(UiWidgetSpec::Slider {
                    value: 1.0,
                    min: 0.0,
                    max: 1.0,
                })
                .focusable(),
        )
        .child(
            UiDocumentNode::new("debug_audio_seek_label")
                .text("Time 0.00s")
                .style(text_style()),
        )
        .child(
            UiDocumentNode::new("debug_audio_seek")
                .layout(UiLayout::default().width_full().height(20.0))
                .widget(UiWidgetSpec::Slider {
                    value: 0.0,
                    min: 0.0,
                    max: 1.0,
                })
                .focusable(),
        )
        .child(
            UiDocumentNode::new("debug_audio_rate_label")
                .text("Rate 1.00")
                .style(text_style()),
        )
        .child(
            UiDocumentNode::new("debug_audio_rate")
                .layout(UiLayout::default().width_full().height(20.0))
                .widget(UiWidgetSpec::Slider {
                    value: 1.0,
                    min: 0.1,
                    max: 4.0,
                })
                .focusable(),
        )
        .child(
            UiDocumentNode::new("debug_audio_toggles")
                .layout(UiLayout::row().height(24.0).gap(12.0))
                .child(UiDocumentNode::new("debug_audio_loop_label").text("Loop"))
                .child(
                    UiDocumentNode::new("debug_audio_loop")
                        .layout(UiLayout::default().size(40.0, 22.0))
                        .widget(UiWidgetSpec::Toggle { on: false }),
                )
                .child(UiDocumentNode::new("debug_audio_spatial_label").text("Spatial"))
                .child(
                    UiDocumentNode::new("debug_audio_spatial")
                        .layout(UiLayout::default().size(40.0, 22.0))
                        .widget(UiWidgetSpec::Toggle { on: true }),
                ),
        )
        .child(
            UiDocumentNode::new("debug_audio_bus_label")
                .text("Source bus")
                .style(text_style()),
        )
        .child(
            UiDocumentNode::new("debug_audio_bus")
                .layout(UiLayout::default().width_full().height(24.0))
                .widget(UiWidgetSpec::Dropdown {
                    options: ALL_BUSES.iter().map(bus_label).collect(),
                    selected: 0,
                    open: false,
                })
                .focusable()
                .style(dropdown_style()),
        )
        .child(
            UiDocumentNode::new("debug_audio_mixer_heading")
                .text("Mixer")
                .style(note_style()),
        )
        .child(buses)
        .child(
            UiDocumentNode::new("debug_audio_status")
                .text("Audio backend: unknown")
                .style(note_style()),
        )
        .child(
            UiDocumentNode::new("debug_audio_voices")
                .text("")
                .style(note_style()),
        )
        .child(
            UiDocumentNode::new("debug_audio_clips")
                .text("")
                .style(note_style()),
        )
        .child(
            UiDocumentNode::new("debug_audio_zones_heading")
                .text("Zones")
                .style(note_style()),
        )
        .child(
            UiDocumentNode::new("debug_audio_zones")
                .text("No audio zones")
                .style(note_style()),
        )
        .scroll();

    let body = UiDocumentNode::new("debug_audio_body")
        .layout(
            UiLayout::row()
                .absolute()
                .inset(ignit_ui::UiEdges {
                    left: UiDimension::Length(8.0),
                    right: UiDimension::Length(8.0),
                    top: UiDimension::Length(34.0),
                    bottom: UiDimension::Length(8.0),
                })
                .gap(8.0),
        )
        .child(left)
        .child(right)
        .child(
            UiDocumentNode::new("debug_audio_empty")
                .layout(
                    UiLayout::default()
                        .width_full()
                        .height(24.0)
                        .absolute()
                        .inset(ignit_ui::UiEdges {
                            left: UiDimension::Length(12.0),
                            right: UiDimension::Length(12.0),
                            top: UiDimension::Length(8.0),
                            bottom: UiDimension::Auto,
                        }),
                )
                .text("No audio sources in this scene")
                .style(note_style()),
        );

    UiDocumentNode::new(WINDOW_ID)
        .layout(
            UiLayout::column()
                .width(480.0)
                .height(640.0)
                .absolute()
                .inset(ignit_ui::UiEdges {
                    left: UiDimension::Length(560.0),
                    right: UiDimension::Auto,
                    top: UiDimension::Length(180.0),
                    bottom: UiDimension::Auto,
                }),
        )
        .widget(UiWidgetSpec::FloatingWindow {
            title: "Audio".into(),
            open: true,
        })
        .style(ignit_ui::UiStyle::default().class("panel"))
        .child(body)
}

pub(super) fn refresh(world: &mut World) {
    let entities = audio_entities(world);
    let preview_path = world
        .get_resource::<AudioInspection>()
        .and_then(|inspection| inspection.preview().map(|clip| clip.path().to_string()));
    let show_entities = !entities.is_empty();
    let show_right = show_entities || preview_path.is_some();
    if let Some(entity) = super::find(world, "debug_audio_entities") {
        super::set_visible(world, entity, show_entities);
    }
    if let Some(entity) = super::find(world, "debug_audio_right") {
        super::set_visible(world, entity, show_right);
    }
    if let Some(entity) = super::find(world, "debug_audio_empty") {
        super::set_visible(world, entity, !show_right);
    }
    let open = world
        .get_resource::<DebugUiState>()
        .is_some_and(|state| state.is_next_panel_visible(PanelId::Audio));
    if let Some(entity) = super::find(world, WINDOW_ID) {
        super::set_panel_open(world, entity, open);
    }

    let selected = selected_entity(world, &entities);
    for index in 0..ROWS {
        let id = format!("{ENTITY_PREFIX}{index}");
        if let Some(entity) = entities.get(index) {
            let label = crate::panels::entity_label(world, entity)
                .unwrap_or_else(|| format!("Entity #{}", entity.index));
            let clip = source_for(world, *entity)
                .map(|source| source.clip.path().to_string())
                .unwrap_or_default();
            super::set_text(world, &id, format!("#{} {label}  {clip}", entity.index));
            set_row_style(world, &id, true, Some(*entity) == selected);
        } else {
            set_row_style(world, &id, false, false);
        }
    }

    refresh_diagnostics(world);
    refresh_zones(world);
    refresh_visualization(world, &entities, preview_path.as_deref());

    let Some(selected) = selected else {
        super::set_text(world, "debug_audio_selected", "No audio source".into());
        return;
    };
    let Some(source) = source_for(world, selected) else {
        return;
    };
    let playback = playback_for(world, selected).unwrap_or_default();
    let duration = playback.duration.max(0.0);
    let volume = source.settings.volume.clamp(0.0, 1.0);
    let rate = source.settings.playback_rate.clamp(0.1, 4.0);
    let state = match playback.state {
        AudioPlaybackState::Playing => "Playing",
        AudioPlaybackState::Paused => "Paused",
        AudioPlaybackState::Stopped => "Stopped",
    };

    super::set_text(
        world,
        "debug_audio_selected",
        format!("{}  ({state})\n{}", source.clip.path(), source.bus.name()),
    );
    super::set_text(
        world,
        "debug_audio_play_label",
        if playback.state == AudioPlaybackState::Playing {
            "Pause".into()
        } else {
            "Play".into()
        },
    );
    set_slider(world, "debug_audio_volume", 0.0, 1.0, volume);
    super::set_text(
        world,
        "debug_audio_volume_label",
        format!("Volume {volume:.2}"),
    );
    set_slider(
        world,
        "debug_audio_seek",
        0.0,
        duration.max(0.001) as f32,
        playback.position as f32,
    );
    super::set_text(
        world,
        "debug_audio_seek_label",
        format!("Time {:.2}s / {:.2}s", playback.position, duration),
    );
    set_slider(world, "debug_audio_rate", 0.1, 4.0, rate);
    super::set_text(world, "debug_audio_rate_label", format!("Rate {rate:.2}"));
    set_toggle(world, "debug_audio_loop", source.settings.looping);
    set_toggle(world, "debug_audio_spatial", source.settings.spatial);
    if let Some(index) = ALL_BUSES.iter().position(|bus| *bus == source.bus) {
        set_dropdown(world, "debug_audio_bus", index);
    }
}

fn refresh_visualization(world: &mut World, entities: &[Entity], preview_path: Option<&str>) {
    let source_path = if preview_path.is_none() {
        selected_entity(world, entities)
            .and_then(|entity| source_for(world, entity))
            .map(|source| source.clip.path().to_string())
    } else {
        None
    };
    let (origin, clip_path) = if let Some(path) = preview_path {
        ("Preview", path.to_string())
    } else if let Some(path) = source_path {
        ("Source", path)
    } else {
        set_visualization_visible(world, false);
        super::set_text(
            world,
            VISUALIZATION_STATUS_ID,
            "No previewed or selected clip".into(),
        );
        return;
    };

    let state = {
        let Some(inspection) = world.get_resource::<AudioInspection>() else {
            set_visualization_visible(world, false);
            super::set_text(
                world,
                VISUALIZATION_STATUS_ID,
                format!("{origin} · {clip_path} · audio module is not registered"),
            );
            return;
        };
        let handle = AudioClipHandle::new(clip_path.as_str());
        inspection
            .state(&handle)
            .cloned()
            .unwrap_or(AudioAnalysisState::Pending)
    };

    match state {
        AudioAnalysisState::Pending => {
            set_visualization_visible(world, false);
            super::set_text(
                world,
                VISUALIZATION_STATUS_ID,
                format!("{origin} · {clip_path} · decoding…"),
            );
        }
        AudioAnalysisState::Failed(error) => {
            set_visualization_visible(world, false);
            super::set_text(
                world,
                VISUALIZATION_STATUS_ID,
                format!("{origin} · {clip_path} · decode failed: {error}"),
            );
        }
        AudioAnalysisState::Ready(analysis) => {
            super::set_text(
                world,
                VISUALIZATION_STATUS_ID,
                format!(
                    "{origin} · {clip_path} · {:.2}s · {} Hz",
                    analysis.duration_seconds, analysis.sample_rate
                ),
            );
            let has_waveform = analysis.waveform.buckets() > 0;
            let has_spectrogram = analysis.spectrogram.columns > 0 && analysis.spectrogram.bins > 0;
            super::set_visible_by_id(world, WAVEFORM_HEADING_ID, has_waveform);
            super::set_visible_by_id(world, WAVEFORM_ID, has_waveform);
            super::set_visible_by_id(world, SPECTROGRAM_HEADING_ID, has_spectrogram);
            super::set_visible_by_id(world, SPECTROGRAM_ID, has_spectrogram);
            if has_waveform {
                set_waveform(
                    world,
                    WAVEFORM_ID,
                    &analysis.waveform.minimums,
                    &analysis.waveform.maximums,
                    analysis.waveform.peak().max(0.001),
                );
            }
            if has_spectrogram {
                set_spectrogram(world, SPECTROGRAM_ID, &analysis.spectrogram);
            }
        }
    }
}

fn set_visualization_visible(world: &mut World, visible: bool) {
    super::set_visible_by_id(world, WAVEFORM_HEADING_ID, visible);
    super::set_visible_by_id(world, WAVEFORM_ID, visible);
    super::set_visible_by_id(world, SPECTROGRAM_HEADING_ID, visible);
    super::set_visible_by_id(world, SPECTROGRAM_ID, visible);
}

fn set_waveform(world: &mut World, id: &str, minimums: &[f32], maximums: &[f32], range: f32) {
    let Some(entity) = super::find(world, id) else {
        return;
    };
    let mut changed = false;
    if let Some(store) = world.get_component_store_mut::<UiWidget>()
        && let Some(widget) = store.get_mut_store().get_component_mut(entity.index)
        && let UiWidgetSpec::Waveform {
            minimums: current_minimums,
            maximums: current_maximums,
            range: current_range,
        } = &mut widget.spec
        && (current_minimums.as_slice() != minimums
            || current_maximums.as_slice() != maximums
            || *current_range != range)
    {
        *current_minimums = minimums.to_vec();
        *current_maximums = maximums.to_vec();
        *current_range = range;
        changed = true;
    }
    if changed {
        super::mark_dirty(world, entity, UiDirty::PAINT);
    }
}

fn set_spectrogram(world: &mut World, id: &str, spectrogram: &Spectrogram) {
    let Some(entity) = super::find(world, id) else {
        return;
    };
    let columns = spectrogram.columns;
    let rows = spectrogram.bins;
    let mut values = vec![0.0_f32; columns * rows];
    for row in 0..rows {
        let bin = rows - 1 - row;
        for column in 0..columns {
            values[row * columns + column] = spectrogram.magnitude(column, bin);
        }
    }
    let mut changed = false;
    if let Some(store) = world.get_component_store_mut::<UiWidget>()
        && let Some(widget) = store.get_mut_store().get_component_mut(entity.index)
        && let UiWidgetSpec::Heatmap {
            columns: current_columns,
            rows: current_rows,
            values: current_values,
        } = &mut widget.spec
        && (*current_columns != columns || *current_rows != rows || *current_values != values)
    {
        *current_columns = columns;
        *current_rows = rows;
        *current_values = values;
        changed = true;
    }
    if changed {
        super::mark_dirty(world, entity, UiDirty::PAINT);
    }
}

pub(super) fn handle_event(world: &mut World, event: &UiEvent) -> bool {
    match event {
        UiEvent::Action { action, .. } if action.name.starts_with(ENTITY_PREFIX) => {
            if let Some(index) = parse_index(&action.name, ENTITY_PREFIX)
                && let Some(entity) = audio_entities(world).get(index).copied()
            {
                crate::handle_debug_message_world(
                    DebugMessage::SelectAudioEntity(Some(entity)),
                    world,
                );
                return true;
            }
            false
        }
        UiEvent::Action { action, .. } if action.name == "debug_audio_play" => {
            let Some(entity) = selected_entity_any(world) else {
                return false;
            };
            let playback = playback_for(world, entity).unwrap_or_default();
            match playback.state {
                AudioPlaybackState::Playing => send_event(world, AudioEvent::Pause(entity)),
                AudioPlaybackState::Paused => send_event(world, AudioEvent::Resume(entity)),
                AudioPlaybackState::Stopped => source_for(world, entity).is_some_and(|source| {
                    send_event(world, AudioEvent::Play(play_request(world, entity, source)))
                }),
            }
        }
        UiEvent::Action { action, .. } if action.name == "debug_audio_stop" => {
            if let Some(entity) = selected_entity_any(world) {
                send_event(world, AudioEvent::Stop(entity));
                return true;
            }
            false
        }
        UiEvent::ValueChanged { id, value, .. } => {
            let Some(entity) = selected_entity_any(world) else {
                return false;
            };
            match id.as_str() {
                "debug_audio_volume" => {
                    if let Ok(volume) = value.parse::<f32>() {
                        let volume = volume.clamp(0.0, 1.0);
                        update_source(world, entity, |source| {
                            source.settings.volume = volume;
                        });
                        send_event(
                            world,
                            AudioEvent::SetVolume {
                                entity,
                                volume,
                                fade: None,
                            },
                        );
                        return true;
                    }
                }
                "debug_audio_rate" => {
                    if let Ok(rate) = value.parse::<f32>() {
                        let rate = rate.clamp(0.1, 4.0);
                        update_source(world, entity, |source| {
                            source.settings.playback_rate = rate;
                        });
                        send_event(
                            world,
                            AudioEvent::SetPlaybackRate {
                                entity,
                                rate,
                                fade: None,
                            },
                        );
                        return true;
                    }
                }
                "debug_audio_seek" => {
                    if let Ok(position) = value.parse::<f64>() {
                        send_event(world, AudioEvent::Seek { entity, position });
                        return true;
                    }
                }
                "debug_audio_loop" => {
                    if let Ok(looping) = value.parse::<bool>() {
                        update_source(world, entity, |source| {
                            source.settings.looping = looping;
                        });
                        send_event(world, AudioEvent::SetLooping { entity, looping });
                        return true;
                    }
                }
                "debug_audio_spatial" => {
                    if let Ok(spatial) = value.parse::<bool>() {
                        if let Some(source) = update_source(world, entity, |source| {
                            source.settings.spatial = spatial;
                        }) {
                            restart_source(world, entity, source);
                        }
                        return true;
                    }
                }
                "debug_audio_bus" => {
                    if let Ok(index) = value.parse::<usize>()
                        && let Some(bus) = ALL_BUSES.get(index).cloned()
                    {
                        if let Some(source) = update_source(world, entity, |source| {
                            source.bus = bus;
                        }) {
                            restart_source(world, entity, source);
                        }
                        return true;
                    }
                }
                "debug_audio_master" => {
                    if let Ok(volume) = value.parse::<f32>()
                        && let Some(mut settings) = world.get_resource_mut::<AudioSettings>()
                    {
                        settings.set_master_volume(volume);
                        return true;
                    }
                }
                _ if id.as_str().starts_with("debug_audio_bus_") => {
                    if let Some(bus) = id.as_str().strip_prefix("debug_audio_bus_")
                        && let Ok(volume) = value.parse::<f32>()
                    {
                        let bus = AudioBusId::from_name(bus);
                        send_event(
                            world,
                            AudioEvent::SetBusVolume {
                                bus,
                                volume: volume.clamp(0.0, 1.0),
                                fade: None,
                            },
                        );
                        return true;
                    }
                }
                _ => {}
            }
            false
        }
        _ => false,
    }
}

fn audio_entities(world: &World) -> Vec<Entity> {
    let Some(store) = world.get_component_store::<AudioSource>() else {
        return Vec::new();
    };
    world
        .entities()
        .filter(|entity| store.get_component(entity.index).is_some())
        .take(ROWS)
        .collect()
}

fn selected_entity(world: &World, entities: &[Entity]) -> Option<Entity> {
    world
        .get_resource::<DebugUiState>()
        .and_then(|state| state.audio_entity)
        .filter(|entity| entities.contains(entity))
        .or_else(|| entities.first().copied())
}

fn selected_entity_any(world: &World) -> Option<Entity> {
    let entities = audio_entities(world);
    selected_entity(world, &entities)
}

fn source_for(world: &World, entity: Entity) -> Option<AudioSource> {
    world
        .get_component_store::<AudioSource>()
        .and_then(|store| {
            store
                .sparse
                .get(entity.index)
                .copied()
                .flatten()
                .and_then(|row| store.components.get(row))
                .cloned()
        })
}

fn playback_for(world: &World, entity: Entity) -> Option<AudioPlayback> {
    world
        .get_component_store::<AudioPlayback>()
        .and_then(|store| {
            store
                .sparse
                .get(entity.index)
                .copied()
                .flatten()
                .and_then(|row| store.components.get(row))
                .copied()
        })
}

fn update_source(
    world: &mut World,
    entity: Entity,
    update: impl FnOnce(&mut AudioSource),
) -> Option<AudioSource> {
    let store = world.get_component_store_mut::<AudioSource>()?;
    let source = store.get_mut_store().get_component_mut(entity.index)?;
    update(source);
    Some(source.clone())
}

fn play_request(world: &World, entity: Entity, source: AudioSource) -> AudioPlayRequest {
    let position = world
        .get_component_store::<Position>()
        .and_then(|store| store.get_component(entity.index).copied())
        .map(|position| position.0);
    let mut request = AudioPlayRequest::new(source.clip).on_bus(source.bus);
    request = request.with_settings(source.settings);
    request.entity = Some(entity);
    request.position = position;
    request
}

fn restart_source(world: &mut World, entity: Entity, source: AudioSource) {
    send_event(world, AudioEvent::Stop(entity));
    send_event(world, AudioEvent::Play(play_request(world, entity, source)));
}

fn send_event(world: &mut World, event: AudioEvent) -> bool {
    if let Some(mut events) = world.get_resource_mut::<Events<AudioEvent>>() {
        events.send(event);
        true
    } else {
        false
    }
}

fn refresh_diagnostics(world: &mut World) {
    let diagnostics = world
        .get_resource::<AudioDiagnostics>()
        .map(|values| (*values).clone());
    let settings = world
        .get_resource::<AudioSettings>()
        .map(|values| (*values).clone());
    let (status, voices, clips, listener) = match diagnostics {
        Some(ref diagnostics) => (
            format!("Audio backend: {}", diagnostics.status),
            format!(
                "Voices: {} active, {} dropped",
                diagnostics.active_voices, diagnostics.dropped_voices
            ),
            format!(
                "Clips: {} loaded, {} failed",
                diagnostics.loaded_clips, diagnostics.failed_clips
            ),
            diagnostics.listener,
        ),
        None => (
            "Audio backend: not installed".to_string(),
            String::new(),
            String::new(),
            false,
        ),
    };
    super::set_text(world, "debug_audio_status", status);
    super::set_text(world, "debug_audio_voices", voices);
    super::set_text(world, "debug_audio_clips", clips);
    super::set_text(
        world,
        "debug_audio_master_label",
        format!(
            "Master {:.2}{}",
            settings.as_ref().map_or(1.0, AudioSettings::master_volume),
            if listener { "" } else { " (no listener)" }
        ),
    );
    set_slider(
        world,
        "debug_audio_master",
        0.0,
        1.0,
        settings.as_ref().map_or(1.0, AudioSettings::master_volume),
    );

    for bus in BUS_ROWS {
        let id = format!("debug_audio_bus_{}", bus.name());
        let volume = diagnostics
            .as_ref()
            .and_then(|diagnostics| {
                diagnostics
                    .bus_volumes
                    .iter()
                    .find(|(candidate, _)| *candidate == bus)
                    .map(|(_, volume)| *volume)
            })
            .unwrap_or(1.0);
        set_slider(world, &id, 0.0, 1.0, volume);
        super::set_text(
            world,
            &format!("debug_audio_bus_label_{}", bus.name()),
            format!("{} {volume:.2}", bus_label(&bus)),
        );
    }
}

fn refresh_zones(world: &mut World) {
    let summary = zone_summary(world);
    super::set_text(world, "debug_audio_zones", summary);
}

fn zone_summary(world: &World) -> String {
    const MAX_ZONES: usize = 8;
    let Some(zones) = world.get_component_store::<AudioZone>() else {
        return "No audio zones".to_string();
    };
    let triggers = world.get_component_store::<AudioZoneTrigger>();
    let state = world
        .get_resource::<AudioZoneState>()
        .map(|state| state.clone());
    let mut entries: Vec<(Entity, AudioZone, Option<AudioZoneTrigger>)> = world
        .entities()
        .filter_map(|entity| {
            let zone = zones.get_component(entity.index)?.clone();
            let trigger = triggers
                .as_ref()
                .and_then(|store| store.get_component(entity.index).cloned());
            Some((entity, zone, trigger))
        })
        .collect();
    entries.sort_by(|a, b| {
        b.1.priority
            .cmp(&a.1.priority)
            .then_with(|| a.0.index.cmp(&b.0.index))
    });
    if entries.is_empty() {
        return "No audio zones".to_string();
    }
    let mut lines = Vec::new();
    let listener = state
        .as_ref()
        .and_then(|state| state.listener_zone)
        .map_or_else(
            || "Listener: outside all zones".to_string(),
            |entity| {
                let acoustics = entries
                    .iter()
                    .find(|(candidate, _, _)| *candidate == entity)
                    .map_or("unknown", |(_, zone, _)| acoustics_label(zone.acoustics));
                format!("Listener: #{} ({acoustics})", entity.index)
            },
        );
    lines.push(listener);
    let total = entries.len();
    for (entity, zone, trigger) in entries.into_iter().take(MAX_ZONES) {
        let mut line = format!("#{} {}", entity.index, acoustics_label(zone.acoustics));
        match zone.shape {
            AudioZoneShape::Sphere { radius } => {
                line.push_str(&format!(" sphere r={radius:.1}"));
            }
            AudioZoneShape::Box { half_extents } => {
                line.push_str(&format!(
                    " box {:.1}x{:.1}x{:.1}",
                    half_extents.x, half_extents.y, half_extents.z
                ));
            }
        }
        if !zone.enabled {
            line.push_str(" (off)");
        }
        if zone.isolation > 0.0 {
            line.push_str(&format!(" iso={:.2}", zone.isolation.clamp(0.0, 1.0)));
        }
        if !zone.audible_outside {
            line.push_str(" sealed");
        }
        if let Some(trigger) = trigger {
            line.push_str(&format!(" [{}]", trigger_mode_label(trigger.mode)));
        }
        if state.as_ref().is_some_and(|state| state.contains(entity)) {
            line.push_str(" <- inside");
        }
        lines.push(line);
    }
    if total > MAX_ZONES {
        lines.push(format!("+{} more", total - MAX_ZONES));
    }
    lines.join("\n")
}

fn acoustics_label(acoustics: AudioZoneAcoustics) -> &'static str {
    match acoustics {
        AudioZoneAcoustics::Outdoor => "Outdoor",
        AudioZoneAcoustics::SmallRoom => "SmallRoom",
        AudioZoneAcoustics::Hall => "Hall",
        AudioZoneAcoustics::Cave => "Cave",
        AudioZoneAcoustics::Muffled => "Muffled",
    }
}

fn trigger_mode_label(mode: AudioZoneTriggerMode) -> &'static str {
    match mode {
        AudioZoneTriggerMode::Once => "Once",
        AudioZoneTriggerMode::EveryEnter => "EveryEnter",
        AudioZoneTriggerMode::LoopWhileInside => "Loop",
    }
}

fn set_dropdown(world: &mut World, id: &str, selected: usize) {
    if let Some(entity) = super::find(world, id)
        && let Some(store) = world.get_component_store_mut::<UiWidget>()
        && let Some(widget) = store.get_mut_store().get_component_mut(entity.index)
        && let UiWidgetSpec::Dropdown {
            selected: current, ..
        } = &mut widget.spec
    {
        *current = selected;
    }
}

fn bus_label(bus: &AudioBusId) -> String {
    match bus {
        AudioBusId::Master => "Master".to_string(),
        AudioBusId::Music => "Music".to_string(),
        AudioBusId::Sfx => "Sfx".to_string(),
        AudioBusId::Ui => "Ui".to_string(),
        AudioBusId::Ambient => "Ambient".to_string(),
        AudioBusId::Voice => "Voice".to_string(),
        AudioBusId::Custom(name) => name.to_string(),
    }
}

fn parse_index(name: &str, prefix: &str) -> Option<usize> {
    name.strip_prefix(prefix)?.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bus_labels_cover_custom_buses() {
        assert_eq!(bus_label(&AudioBusId::Sfx), "Sfx");
        assert_eq!(bus_label(&AudioBusId::custom("dialogue")), "dialogue");
    }

    #[test]
    fn zone_labels_cover_all_presets_and_triggers() {
        assert_eq!(acoustics_label(AudioZoneAcoustics::Outdoor), "Outdoor");
        assert_eq!(acoustics_label(AudioZoneAcoustics::SmallRoom), "SmallRoom");
        assert_eq!(acoustics_label(AudioZoneAcoustics::Hall), "Hall");
        assert_eq!(acoustics_label(AudioZoneAcoustics::Cave), "Cave");
        assert_eq!(acoustics_label(AudioZoneAcoustics::Muffled), "Muffled");
        assert_eq!(trigger_mode_label(AudioZoneTriggerMode::Once), "Once");
        assert_eq!(
            trigger_mode_label(AudioZoneTriggerMode::EveryEnter),
            "EveryEnter"
        );
        assert_eq!(
            trigger_mode_label(AudioZoneTriggerMode::LoopWhileInside),
            "Loop"
        );
    }

    #[test]
    fn zone_summary_reports_listener_membership_and_trigger() {
        let mut world = World::new();
        let mut zone = AudioZone::new(AudioZoneShape::Box {
            half_extents: cgmath::Vector3::new(1.0, 2.0, 3.0),
        });
        zone.isolation = 0.55;
        zone.audible_outside = false;
        let mut trigger = AudioZoneTrigger::new("Audio/chime.wav");
        trigger.mode = AudioZoneTriggerMode::EveryEnter;
        let entity = world.spawn_bundle((zone, trigger));
        let mut state = AudioZoneState::default();
        state.listener_zones = vec![entity];
        state.listener_zone = Some(entity);
        world.insert_resource(state);

        let summary = zone_summary(&world);
        assert!(summary.contains("Listener: #0 (Hall)"));
        assert!(summary.contains("Hall box 1.0x2.0x3.0"));
        assert!(summary.contains("iso=0.55"));
        assert!(summary.contains("sealed"));
        assert!(summary.contains("[EveryEnter]"));
        assert!(summary.contains("<- inside"));
    }

    #[test]
    fn parse_index_requires_the_prefix() {
        assert_eq!(
            parse_index("debug_audio_entity_12", ENTITY_PREFIX),
            Some(12)
        );
        assert_eq!(parse_index("other_12", ENTITY_PREFIX), None);
    }

    #[test]
    fn audio_panel_renders_preview_waveform_and_spectrogram_states() {
        use std::sync::Arc;

        use ignit_audio::{
            AudioAnalysisConfig, AudioAnalysisState, AudioClipHandle, AudioInspection,
            analyze_samples,
        };
        use ignit_ui::UiStyle;

        let mut world = World::new();
        let mut state = DebugUiState::new(winit::keyboard::KeyCode::F1);
        state.next_visible = true;
        state.next_panels[PanelId::Audio.index()] = true;
        world.insert_resource(state);
        let _ = crate::next::build_document(&mut world).expect("document");
        let mut inspection = AudioInspection::new();
        inspection.set_preview(Some(AudioClipHandle::new("Audio/room.ogg")));
        world.insert_resource(inspection);
        refresh(&mut world);

        let text_of = |world: &World, id: &str| {
            crate::next::find(world, id)
                .and_then(|entity| {
                    world
                        .get_component_store::<ignit_ui::UiText>()
                        .and_then(|store| store.get_component(entity.index).cloned())
                })
                .map(|text| text.value)
                .unwrap_or_default()
        };
        let visible_of = |world: &World, id: &str| {
            crate::next::find(world, id).is_some_and(|entity| {
                world
                    .get_component_store::<UiStyle>()
                    .and_then(|store| store.get_component(entity.index).cloned())
                    .is_some_and(|style| style.visible == Some(true))
            })
        };

        assert!(text_of(&world, VISUALIZATION_STATUS_ID).contains("decoding"));
        assert!(!visible_of(&world, WAVEFORM_ID));

        let analysis = analyze_samples(
            &[0.5, -0.5, 0.25, -0.25],
            8_000,
            AudioAnalysisConfig::default(),
        );
        world
            .get_resource_mut::<AudioInspection>()
            .unwrap()
            .set_clip_state(
                AudioClipHandle::new("Audio/room.ogg"),
                AudioAnalysisState::Ready(Arc::new(analysis.clone())),
            );
        refresh(&mut world);
        assert!(text_of(&world, VISUALIZATION_STATUS_ID).contains("Preview"));
        assert!(text_of(&world, VISUALIZATION_STATUS_ID).contains("Audio/room.ogg"));
        assert!(visible_of(&world, WAVEFORM_ID));
        assert!(visible_of(&world, SPECTROGRAM_ID));
        let waveform = crate::next::find(&world, WAVEFORM_ID).expect("waveform node");
        let spec = world
            .get_component_store::<UiWidget>()
            .and_then(|store| {
                store
                    .get_component(waveform.index)
                    .map(|widget| widget.spec.clone())
            })
            .expect("waveform widget");
        match spec {
            UiWidgetSpec::Waveform {
                minimums, maximums, ..
            } => {
                assert_eq!(minimums, analysis.waveform.minimums);
                assert_eq!(maximums, analysis.waveform.maximums);
            }
            other => panic!("expected waveform, got {other:?}"),
        }
        let spectrogram = crate::next::find(&world, SPECTROGRAM_ID).expect("spectrogram node");
        let spec = world
            .get_component_store::<UiWidget>()
            .and_then(|store| {
                store
                    .get_component(spectrogram.index)
                    .map(|widget| widget.spec.clone())
            })
            .expect("heatmap widget");
        match spec {
            UiWidgetSpec::Heatmap {
                columns,
                rows,
                values,
            } => {
                assert_eq!(columns, analysis.spectrogram.columns);
                assert_eq!(rows, analysis.spectrogram.bins);
                assert_eq!(values.len(), columns * rows);
            }
            other => panic!("expected heatmap, got {other:?}"),
        }

        world
            .get_resource_mut::<AudioInspection>()
            .unwrap()
            .set_clip_state(
                AudioClipHandle::new("Audio/room.ogg"),
                AudioAnalysisState::Failed(Arc::from("bad codec")),
            );
        refresh(&mut world);
        assert!(text_of(&world, VISUALIZATION_STATUS_ID).contains("decode failed"));
        assert!(!visible_of(&world, WAVEFORM_ID));
        assert!(!visible_of(&world, SPECTROGRAM_ID));
    }
}
