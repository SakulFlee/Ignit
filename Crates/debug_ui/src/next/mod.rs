//! ECS-native debug overlay.
//!
//! Add [`DebugUiModule`] after `UiRenderModule`, then press its toggle key.
//! Debug overlay categories are exposed in the searchable Quick Settings menu
//! opened with the physical backquote key or controller `L1+R1`.

use std::collections::{BTreeSet, VecDeque};
use std::time::{Duration, Instant};

use ignit_app::{Module, RenderSettings, UiSystem};
use ignit_debug_render::{DebugRenderSettings, DebugToggleState};
use ignit_ecs::{Entity, IntoSystem, System, World};
use ignit_ecs_bridge::{
    DebugSelectedEntity, FpsStats, FrameTimings, PerformanceLogConfig, TimingsHistoryConfig,
};
use ignit_physics::{
    PhysicsDiagnostics2D, PhysicsDiagnostics3D, PhysicsTimingHistory, PhysicsTimingMetric,
};
use ignit_ui::{
    UiAction, UiBuilder, UiDimension, UiDirty, UiDockState, UiDocumentNode, UiEdges, UiEvent,
    UiGraphSeries, UiGraphStyle, UiId, UiInteraction, UiLayout, UiStyle, UiText, UiTextStyle,
    UiView, UiWidget, UiWidgetSpec,
};
use ignit_ui_render::UiTextResource;
use log::{debug, warn};
use winit::keyboard::KeyCode;

use crate::state::{DebugMessage, DebugUiState, GraphMetric, GraphSeries, PanelId, format_seconds};

mod animation;
mod audio;
mod console;
mod ecs;
mod pipeline;
mod rendering;

const REFRESH: Duration = Duration::from_millis(33);
/// Graphs are heavier than the table and stable axes make them readable at a
/// lower cadence. Values and row highlights still refresh at [`REFRESH`].
const GRAPH_REFRESH: Duration = Duration::from_millis(50);
const PANEL_ID: &str = "debug_next_perf_window";
const ROOT_ID: &str = "debug_next_root";
const HELP_WINDOW_ID: &str = "debug_help_window";
const MOBILE_ROOT_ID: &str = "debug_next_mobile_root";
const MOBILE_BUTTON_ID: &str = "debug_next_mobile_toggle";
const MOBILE_TOGGLE_ACTION: &str = "debug_next_mobile_toggle";

/// Window IDs of the seven debug panels, in toolbar order.
///
/// Editors that host the panels in their own dock use these IDs to place and
/// reparent the existing floating windows.
pub const EDITOR_PANEL_IDS: [&str; 7] = [
    PANEL_ID,
    console::WINDOW_ID,
    rendering::WINDOW_ID,
    animation::WINDOW_ID,
    ecs::WINDOW_ID,
    pipeline::WINDOW_ID,
    audio::WINDOW_ID,
];
/// One slot per selectable series, hidden until it is pinned.
const GRAPH_SLOTS: usize = ignit_ecs_bridge::TIMING_STAGES.len() + 2;
/// Bars drawn per series. Longer windows are aggregated into this many
/// buckets so the bars keep their width instead of squeezing more samples in.
const MAX_GRAPH_SAMPLES: usize = 120;
/// Rolling window used by the average/min/max metrics, in seconds.
const ROLLING_WINDOW_SECS: f64 = 1.0;
/// Values above this are treated as timestamp-readback garbage.
const MAX_GRAPH_VALUE: f32 = 10_000.0;

const GOOD_COLOR: [f32; 4] = [0.50, 0.90, 0.60, 1.0];
const WARN_COLOR: [f32; 4] = [1.00, 0.80, 0.40, 1.0];
const BAD_COLOR: [f32; 4] = [1.00, 0.50, 0.45, 1.0];

const LAST_COLOR: [f32; 4] = GOOD_COLOR;
const AVG_COLOR: [f32; 4] = [0.40, 0.80, 1.00, 1.0];
const MIN_COLOR: [f32; 4] = [0.45, 0.60, 1.00, 1.0];
const MAX_COLOR: [f32; 4] = WARN_COLOR;

/// `All` modes keep the four statistics visually distinct. Only the average
/// follows the health palette.
const ALL_LAST_COLOR: [f32; 4] = [0.30, 0.85, 1.00, 1.0];
const ALL_MIN_COLOR: [f32; 4] = [0.72, 0.45, 1.00, 1.0];
const ALL_MAX_COLOR: [f32; 4] = [1.00, 0.55, 0.25, 1.0];

/// Legend entries for the `All` metric, matching the plotted series order and
/// colours in [`graph_plot_view`].
const ALL_LEGEND: [(&str, [f32; 4]); 4] = [
    ("Last", ALL_LAST_COLOR),
    ("Avg", AVG_COLOR),
    ("Min", ALL_MIN_COLOR),
    ("Max", ALL_MAX_COLOR),
];

const METRICS: [GraphMetric; 5] = [
    GraphMetric::Last,
    GraphMetric::Avg,
    GraphMetric::Min,
    GraphMetric::Max,
    GraphMetric::All,
];

const CHART_STYLES: [UiGraphStyle; 4] = [
    UiGraphStyle::Bars,
    UiGraphStyle::Line,
    UiGraphStyle::Area,
    UiGraphStyle::Scatter,
];

/// New-UI debug overlay. Add after `UiRenderModule`.
pub struct DebugUiModule {
    toggle_key: KeyCode,
    allow_in_release: bool,
    toggle_enabled: bool,
}

impl Default for DebugUiModule {
    fn default() -> Self {
        Self::new()
    }
}

impl DebugUiModule {
    /// Creates the debug overlay module toggled with `F1`, active only in debug
    /// builds.
    pub fn new() -> Self {
        Self {
            toggle_key: KeyCode::F1,
            allow_in_release: false,
            toggle_enabled: true,
        }
    }

    /// Sets the key that shows or hides the debug overlay.
    pub fn with_toggle_key(mut self, key: KeyCode) -> Self {
        self.toggle_key = key;
        self
    }

    /// Disables the debug overlay's own toggle and plain panel shortcuts.
    ///
    /// Use when a host (for example the editor) owns panel visibility. Quick
    /// Settings registrations are still installed.
    pub fn without_toggle(mut self) -> Self {
        self.toggle_enabled = false;
        self
    }

    /// Enables the debug overlay in release builds as well as debug builds.
    pub fn allow_in_release(mut self) -> Self {
        self.allow_in_release = true;
        self
    }

    fn enabled(&self) -> bool {
        self.allow_in_release || cfg!(debug_assertions)
    }
}

#[derive(Clone, Copy)]
struct DebugUiRoot {
    root: Entity,
    panel: Entity,
    mobile: Entity,
}

impl Module for DebugUiModule {
    fn setup(
        &self,
        ecs: &mut World,
        _device: &wgpu::Device,
        _queue: &wgpu::Queue,
    ) -> Vec<Box<dyn System>> {
        if !self.enabled() {
            return Vec::new();
        }
        if ecs.get_resource::<UiTextResource>().is_none() {
            warn!("DebugUiModule requires UiRenderModule; debug UI stays hidden");
            return Vec::new();
        }

        crate::editable::register_builtin_editable_fields();
        crate::quick_settings::register(ecs);
        let shared_state = if let Some(mut state) = ecs.get_resource_mut::<DebugUiState>() {
            // Reuse the state a host may already have inserted (for example
            // from a custom module) but keep this module's toggle key.
            state.next_toggle_key = self.toggle_key;
            true
        } else {
            false
        };
        if !shared_state {
            let mut state = DebugUiState::new(self.toggle_key);
            state.panels = [true, false, false, false, false, false, false];
            state.next_toggle_key = self.toggle_key;
            ecs.insert_resource(state);
        }
        ecs.insert_resource(DebugSelectedEntity::default());
        if ecs
            .get_resource::<crate::light_camera::DebugLightCamera>()
            .is_none()
        {
            ecs.insert_resource(crate::light_camera::DebugLightCamera::default());
        }
        if ecs.get_resource::<TimingsHistoryConfig>().is_none() {
            ecs.insert_resource(TimingsHistoryConfig::default());
        }

        let Some((root, panel)) = build_document(ecs) else {
            warn!("DebugUiModule: failed to build the debug document");
            return Vec::new();
        };
        let Some(mobile) = ecs
            .get_resource::<ignit_ui::UiForest>()
            .and_then(|forest| forest.find(&MOBILE_ROOT_ID.into()))
        else {
            warn!("DebugUiModule: mobile toggle root missing");
            return Vec::new();
        };
        ecs.insert_resource(DebugUiRoot {
            root,
            panel,
            mobile,
        });

        let mut systems: Vec<Box<dyn System>> = Vec::new();
        if self.toggle_enabled {
            systems.push(Box::new(crate::DebugUiToggleSystem::new()));
        }
        systems.push(Box::new(crate::DebugUiCursorSync::new()));
        systems.push(crate::sys_sync_timings_history.into_system());
        systems.push(Box::new(crate::light_camera::DebugLightCameraSystem::new()));
        systems
    }

    fn ui_systems(&self, ecs: &mut World) -> Vec<Box<dyn UiSystem>> {
        if !self.enabled() {
            return Vec::new();
        }
        let Some(root) = ecs.get_resource::<DebugUiRoot>().map(|root| *root) else {
            return Vec::new();
        };
        vec![Box::new(DebugUiSystem {
            state: DebugUiRoot {
                root: root.root,
                panel: root.panel,
                mobile: root.mobile,
            },
            last_refresh: Instant::now() - REFRESH,
            last_graph_refresh: Instant::now() - GRAPH_REFRESH,
            last_visible: None,
            saved_debug_settings: None,
        })]
    }
}

struct DebugUiSystem {
    state: DebugUiRoot,
    last_refresh: Instant,
    last_graph_refresh: Instant,
    last_visible: Option<bool>,
    /// Debug-render settings that were active before the overlay opened.
    saved_debug_settings: Option<DebugRenderSettings>,
}

/// Keeps debug-render visualization changes scoped to the open debug UI.
///
/// Toggles such as wireframes are intended for inspection while the overlay or
/// editor is open. Remember the game's previous settings when the UI becomes
/// visible and restore them when it hides, so returning to gameplay does not
/// leave debug rendering active.
fn sync_debug_render_visibility(
    world: &mut World,
    visible: bool,
    last_visible: &mut Option<bool>,
    saved_debug_settings: &mut Option<DebugRenderSettings>,
) -> bool {
    if *last_visible == Some(visible) {
        return false;
    }
    *last_visible = Some(visible);
    if visible {
        if saved_debug_settings.is_none() {
            *saved_debug_settings = world
                .get_resource::<DebugToggleState>()
                .map(|state| state.settings);
        }
    } else if let Some(saved) = saved_debug_settings.take()
        && let Some(mut toggle) = world.get_resource_mut::<DebugToggleState>()
    {
        toggle.settings = saved;
    }
    true
}

fn is_mobile() -> bool {
    cfg!(any(target_os = "android", target_os = "ios"))
}

fn mobile_toggle_requested(world: &World) -> bool {
    world
        .get_resource::<ignit_ecs::Events<UiEvent>>()
        .is_some_and(|events| {
            events.read().any(|event| {
                matches!(
                    event,
                    UiEvent::Action { action, .. } if action.name == MOBILE_TOGGLE_ACTION
                )
            })
        })
}

impl UiSystem for DebugUiSystem {
    fn name(&self) -> &str {
        "ignit-debug-ui-next"
    }

    fn run(&mut self, world: &mut World) {
        sync_debug_overview(world);
        let (visible, root_managed) = world
            .get_resource::<DebugUiState>()
            .map(|state| (state.next_visible, state.root_managed))
            .unwrap_or((false, false));
        let visible_changed = sync_debug_render_visibility(
            world,
            visible,
            &mut self.last_visible,
            &mut self.saved_debug_settings,
        );
        if !root_managed {
            // Without a host, this module owns the overlay root. The editor
            // adopts the panels into its dock and hides the root itself, but
            // still needs the panel refreshes below.
            if visible_changed {
                set_visible(world, self.state.root, visible);
                set_visible(world, self.state.mobile, !visible && is_mobile());
                debug!("debug UI {}", if visible { "shown" } else { "hidden" });
            }
            if !visible {
                if !mobile_toggle_requested(world) {
                    return;
                }
                if let Some(mut state) = world.get_resource_mut::<DebugUiState>() {
                    state.toggle_next_visibility();
                }
                sync_debug_render_visibility(
                    world,
                    true,
                    &mut self.last_visible,
                    &mut self.saved_debug_settings,
                );
                set_visible(world, self.state.root, true);
                set_visible(world, self.state.mobile, false);
                debug!("debug UI shown");
            }
        }

        sync_dock_closed_panels(world);
        sync_windows(world);
        handle_events(world, self.state.panel);
        if self.last_refresh.elapsed() < REFRESH {
            return;
        }
        self.last_refresh = Instant::now();
        let graph_due = self.last_graph_refresh.elapsed() >= GRAPH_REFRESH;
        if graph_due {
            self.last_graph_refresh = Instant::now();
        }
        let panels = {
            let dock = world.get_resource::<UiDockState>();
            let dock = dock.as_deref();
            world
                .get_resource::<DebugUiState>()
                .map(|state| {
                    (
                        panel_needs_refresh(&state, dock, PanelId::Performance),
                        panel_needs_refresh(&state, dock, PanelId::Console),
                        panel_needs_refresh(&state, dock, PanelId::Rendering),
                        panel_needs_refresh(&state, dock, PanelId::Animation),
                        panel_needs_refresh(&state, dock, PanelId::Ecs),
                        panel_needs_refresh(&state, dock, PanelId::Pipeline),
                        panel_needs_refresh(&state, dock, PanelId::Audio),
                    )
                })
                .unwrap_or_default()
        };
        if panels.0 {
            refresh_performance(world, graph_due);
        }
        if panels.1 {
            console::refresh(world);
        }
        if panels.2 {
            rendering::refresh(world);
        }
        if panels.3 {
            animation::refresh(world);
        }
        if panels.4 {
            ecs::refresh(world);
        }
        if panels.5 {
            pipeline::refresh(world);
        }
        if panels.6 {
            audio::refresh(world);
        }
    }
}

fn handle_events(world: &mut World, panel: Entity) {
    let events: Vec<UiEvent> = world
        .get_resource::<ignit_ecs::Events<UiEvent>>()
        .map(|events| events.read().cloned().collect())
        .unwrap_or_default();
    for event in events {
        if animation::handle_event(world, &event)
            || audio::handle_event(world, &event)
            || rendering::handle_event(world, &event)
            || pipeline::handle_event(world, &event)
        {
            continue;
        }
        if ecs::handle_event(world, &event) {
            continue;
        }
        match event {
            UiEvent::ValueChanged { id, value, .. } if id.as_str() == "debug_perf_window" => {
                if let Ok(seconds) = value.parse::<f32>()
                    && seconds.is_finite()
                {
                    crate::handle_debug_message_world(DebugMessage::SetGraphWindow(seconds), world);
                }
            }
            UiEvent::Action { action, .. } if action.name == "debug_perf_series_fps" => {
                crate::handle_debug_message_world(
                    DebugMessage::ToggleGraphSeries(GraphSeries::Fps),
                    world,
                );
            }
            UiEvent::Action { action, .. } if action.name == "debug_perf_series_cdt" => {
                crate::handle_debug_message_world(
                    DebugMessage::ToggleGraphSeries(GraphSeries::Cdt),
                    world,
                );
            }
            UiEvent::Action { action, .. } if action.name.starts_with("debug_perf_series_") => {
                if let Some(index) = stage_series_action(&action.name)
                    && index < ignit_ecs_bridge::TIMING_STAGES.len()
                {
                    crate::handle_debug_message_world(
                        DebugMessage::ToggleGraphSeries(GraphSeries::Stage(index)),
                        world,
                    );
                }
            }
            UiEvent::Action { action, .. }
                if action.name.starts_with("debug_perf_physics_2d_series_") =>
            {
                if let Some(index) =
                    physics_series_action(&action.name, "debug_perf_physics_2d_series_")
                    && index < PhysicsTimingMetric::COUNT
                {
                    crate::handle_debug_message_world(
                        DebugMessage::ToggleGraphSeries(GraphSeries::Physics2D(index)),
                        world,
                    );
                }
            }
            UiEvent::Action { action, .. }
                if action.name.starts_with("debug_perf_physics_3d_series_") =>
            {
                if let Some(index) =
                    physics_series_action(&action.name, "debug_perf_physics_3d_series_")
                    && index < PhysicsTimingMetric::COUNT
                {
                    crate::handle_debug_message_world(
                        DebugMessage::ToggleGraphSeries(GraphSeries::Physics3D(index)),
                        world,
                    );
                }
            }
            UiEvent::ValueChanged { id, value, .. } if id.as_str() == "debug_perf_console" => {
                if let Ok(on) = value.parse::<bool>() {
                    crate::handle_debug_message_world(
                        DebugMessage::SetPerformanceLogging(on),
                        world,
                    );
                }
            }
            UiEvent::ValueChanged { id, value, .. } if id.as_str() == "debug_perf_csv" => {
                if let Ok(on) = value.parse::<bool>() {
                    crate::handle_debug_message_world(DebugMessage::SetPerformanceCsv(on), world);
                }
            }
            UiEvent::Action { action, .. } if action.name == "debug_perf_hide" => {
                crate::handle_debug_message_world(
                    DebugMessage::HideNextPanel(PanelId::Performance),
                    world,
                );
                let _ = panel;
            }
            UiEvent::Action { action, .. } if action.name == "debug_toggle_perf" => {
                crate::handle_debug_message_world(
                    DebugMessage::ToggleNextPanel(PanelId::Performance),
                    world,
                );
            }
            UiEvent::Action { action, .. } if action.name == "debug_toggle_console" => {
                crate::handle_debug_message_world(
                    DebugMessage::ToggleNextPanel(PanelId::Console),
                    world,
                );
            }
            UiEvent::Action { action, .. } if action.name == "debug_toggle_ecs" => {
                crate::handle_debug_message_world(
                    DebugMessage::ToggleNextPanel(PanelId::Ecs),
                    world,
                );
            }
            UiEvent::Action { action, .. } if action.name == "debug_toggle_rendering" => {
                crate::handle_debug_message_world(
                    DebugMessage::ToggleNextPanel(PanelId::Rendering),
                    world,
                );
            }
            UiEvent::Action { action, .. } if action.name == "debug_toggle_animation" => {
                crate::handle_debug_message_world(
                    DebugMessage::ToggleNextPanel(PanelId::Animation),
                    world,
                );
            }
            UiEvent::Action { action, .. } if action.name == "debug_toggle_audio" => {
                crate::handle_debug_message_world(
                    DebugMessage::ToggleNextPanel(PanelId::Audio),
                    world,
                );
            }
            UiEvent::Action { action, .. } if action.name == "debug_toggle_pipeline" => {
                crate::handle_debug_message_world(
                    DebugMessage::ToggleNextPanel(PanelId::Pipeline),
                    world,
                );
            }
            UiEvent::Action { action, .. } if action.name == "debug_toggle_help" => {
                if let Some(mut state) = world.get_resource_mut::<DebugUiState>() {
                    state.toggle_help();
                }
            }
            UiEvent::Action { action, .. } if action.name == "debug_help_hide" => {
                if let Some(mut state) = world.get_resource_mut::<DebugUiState>() {
                    state.hide_help();
                }
            }
            UiEvent::Action { action, .. } if action.name == "debug_hide_all" => {
                crate::handle_debug_message_world(DebugMessage::HideDebugUiNext, world);
            }
            UiEvent::Action { action, .. } if action.name == "debug_console_clear" => {
                crate::handle_debug_message_world(DebugMessage::ClearLog, world);
            }
            UiEvent::Action { action, .. } if action.name == "debug_console_hide" => {
                crate::handle_debug_message_world(
                    DebugMessage::HideNextPanel(PanelId::Console),
                    world,
                );
            }
            UiEvent::Action { action, .. } if action.name.starts_with("debug_console_level_") => {
                let index = action
                    .name
                    .rsplit('_')
                    .next()
                    .and_then(|value| value.parse::<usize>().ok());
                if let Some(index) = index
                    && let Some((_, level)) = console::levels().get(index)
                {
                    crate::handle_debug_message_world(DebugMessage::SetMinLevel(*level), world);
                }
            }
            _ => {}
        }
    }
}

fn mobile_root() -> UiDocumentNode {
    let mut root = UiDocumentNode::new(MOBILE_ROOT_ID)
        .layout(UiLayout::column().width_full().height_full())
        .style(UiStyle::default().visible(false))
        .child(
            UiDocumentNode::new(MOBILE_BUTTON_ID)
                .layout(UiLayout::row().size(88.0, 32.0).absolute().inset(UiEdges {
                    left: UiDimension::Auto,
                    right: UiDimension::Length(12.0),
                    top: UiDimension::Auto,
                    bottom: UiDimension::Length(12.0),
                }))
                .widget(UiWidgetSpec::Button {
                    label: "Debug".into(),
                })
                .action(UiAction::new(MOBILE_TOGGLE_ACTION))
                .focusable()
                .style(UiStyle::default().class("panel").padding_text(UiTextStyle {
                    size: 12.0,
                    wrap: ignit_ui::UiTextWrap::NoWrap,
                    ..Default::default()
                }))
                .child(
                    UiDocumentNode::new("debug_next_mobile_toggle_label")
                        .text("Debug")
                        .style(UiStyle::default().padding_text(UiTextStyle {
                            size: 12.0,
                            wrap: ignit_ui::UiTextWrap::NoWrap,
                            ..Default::default()
                        })),
                ),
        );
    root.view = Some(UiView::new(1280.0, 720.0));
    root
}

fn help_window() -> UiDocumentNode {
    let mut content = UiDocumentNode::new("debug_help_content")
        .layout(
            UiLayout::column()
                .absolute()
                .inset(ignit_ui::UiEdges {
                    left: UiDimension::Length(10.0),
                    right: UiDimension::Length(10.0),
                    top: UiDimension::Length(34.0),
                    bottom: UiDimension::Length(10.0),
                })
                .gap(5.0),
        )
        .child(
            UiDocumentNode::new("debug_help_title")
                .text("Debug shortcuts")
                .style(UiStyle::default().padding_text(UiTextStyle {
                    size: 14.0,
                    wrap: ignit_ui::UiTextWrap::NoWrap,
                    ..Default::default()
                })),
        );
    for (index, (key, description)) in [
        ("F1", "Show/hide the debug UI"),
        ("F2", "Performance panel"),
        ("F3", "ECS panel"),
        ("F4", "Console panel"),
        ("F5", "Rendering panel"),
        ("F6", "Animation panel"),
        ("F7", "Pipeline panel"),
        ("F8", "This shortcut window"),
        ("F10", "Audio panel"),
        ("`", "Open/close Quick Settings"),
        ("L1+R1", "Open/close Quick Settings (controller)"),
        ("Up/Down", "Select a Quick Settings row"),
        ("Enter / A", "Toggle or cycle the selected row"),
        ("Left/Right", "Change the selected choice"),
        ("Esc / B", "Close Quick Settings"),
    ]
    .into_iter()
    .enumerate()
    {
        content = content.child(
            UiDocumentNode::new(format!("debug_help_row_{index}"))
                .text(format!("{key:<9} {description}"))
                .style(UiStyle::default().padding_text(UiTextStyle {
                    size: 12.0,
                    wrap: ignit_ui::UiTextWrap::NoWrap,
                    ..Default::default()
                })),
        );
    }

    UiDocumentNode::new(HELP_WINDOW_ID)
        .layout(
            UiLayout::column()
                .width(460.0)
                .height(680.0)
                .absolute()
                .inset(ignit_ui::UiEdges {
                    left: UiDimension::Length(40.0),
                    right: UiDimension::Auto,
                    top: UiDimension::Length(24.0),
                    bottom: UiDimension::Auto,
                }),
        )
        .widget(UiWidgetSpec::FloatingWindow {
            title: "Shortcuts".into(),
            open: false,
        })
        .style(UiStyle::default().class("panel").visible(false))
        .child(content)
}

fn build_document(world: &mut World) -> Option<(Entity, Entity)> {
    let initial_style = world
        .get_resource::<DebugUiState>()
        .map_or_else(UiGraphStyle::default, |state| state.graph_style);
    let initial_chart = CHART_STYLES
        .iter()
        .position(|style| *style == initial_style)
        .unwrap_or(0);

    let mut content = UiDocumentNode::new("debug_next_perf_scroll")
        .layout(
            UiLayout::column()
                .absolute()
                .inset(ignit_ui::UiEdges {
                    left: ignit_ui::UiDimension::Length(10.0),
                    right: ignit_ui::UiDimension::Length(10.0),
                    top: ignit_ui::UiDimension::Length(34.0),
                    bottom: ignit_ui::UiDimension::Length(10.0),
                })
                .gap(6.0),
        )
        .scroll();

    content = content
        .child(
            UiDocumentNode::new("debug_perf_fps")
                .text("FPS: --")
                .action(UiAction::new("debug_perf_series_fps"))
                .focusable()
                .style(UiStyle::default().padding_text(ignit_ui::UiTextStyle {
                    size: 22.0,
                    weight: 600,
                    ..Default::default()
                })),
        )
        .child(
            UiDocumentNode::new("debug_perf_frame")
                .text("Frame: -- ms")
                .action(UiAction::new("debug_perf_series_cdt"))
                .focusable(),
        )
        .child(
            UiDocumentNode::new("debug_perf_window_row")
                .layout(
                    UiLayout::row()
                        .width_full()
                        .height(24.0)
                        .gap(6.0)
                        .padding_edges(ignit_ui::UiEdges {
                            left: ignit_ui::UiLengthPercentage::Zero,
                            right: ignit_ui::UiLengthPercentage::Length(8.0),
                            top: ignit_ui::UiLengthPercentage::Zero,
                            bottom: ignit_ui::UiLengthPercentage::Zero,
                        })
                        .shrink(0.0),
                )
                .child(
                    UiDocumentNode::new("debug_perf_window_label")
                        .layout(UiLayout::default().width(92.0))
                        .text("window 10s")
                        .style(small_style(true)),
                )
                .child(
                    UiDocumentNode::new("debug_perf_window")
                        .layout(UiLayout {
                            flex_grow: 1.0,
                            height: ignit_ui::UiDimension::Length(22.0),
                            ..Default::default()
                        })
                        .widget(UiWidgetSpec::Slider {
                            value: crate::state::DEFAULT_GRAPH_WINDOW_SECS,
                            min: crate::state::MIN_GRAPH_WINDOW_SECS,
                            max: crate::state::MAX_GRAPH_WINDOW_SECS,
                        })
                        .focusable(),
                ),
        )
        .child(
            UiDocumentNode::new("debug_perf_metric_label")
                .text("metric")
                .style(small_style(true)),
        )
        .child(
            UiDocumentNode::new("debug_perf_metric")
                .layout(UiLayout::default().width_full().height(38.0).shrink(0.0))
                .widget(UiWidgetSpec::Dropdown {
                    options: METRICS
                        .iter()
                        .map(|metric| metric_label(*metric).to_string())
                        .collect(),
                    selected: 0,
                    open: false,
                })
                .focusable()
                .style(small_style(false)),
        )
        .child(
            UiDocumentNode::new("debug_perf_chart_label")
                .text("chart")
                .style(small_style(true)),
        )
        .child(
            UiDocumentNode::new("debug_perf_chart")
                .layout(UiLayout::default().width_full().height(38.0).shrink(0.0))
                .widget(UiWidgetSpec::Dropdown {
                    options: CHART_STYLES
                        .iter()
                        .map(|style| chart_label(*style).to_string())
                        .collect(),
                    selected: initial_chart,
                    open: false,
                })
                .focusable()
                .style(small_style(false)),
        )
        .child(
            UiDocumentNode::new("debug_perf_graph_empty")
                .text("no graphs pinned — click a row")
                .style(small_style(true)),
        );

    for slot in 0..GRAPH_SLOTS {
        content = content.child(
            UiDocumentNode::new(format!("debug_perf_graph_slot_{slot}"))
                .layout(
                    UiLayout::column()
                        .width_full()
                        .height(146.0)
                        .gap(2.0)
                        .shrink(0.0),
                )
                .style(UiStyle::default().visible(false))
                .child(
                    UiDocumentNode::new(format!("debug_perf_graph_title_{slot}"))
                        .text("--")
                        .style(small_style(false)),
                )
                .child(graph_legend(slot))
                .child(
                    UiDocumentNode::new(format!("debug_perf_graph_{slot}"))
                        .layout(UiLayout::default().width_full().height(92.0).shrink(0.0))
                        .widget(UiWidgetSpec::Graph {
                            series: Vec::new(),
                            max: 1.0,
                            style: initial_style,
                            y_labels: Vec::new(),
                            x_labels: Vec::new(),
                        }),
                )
                .child(
                    UiDocumentNode::new(format!("debug_perf_graph_axis_{slot}"))
                        .text("0 — 1")
                        .style(small_style(true)),
                ),
        );
    }

    content = content
        .child(UiDocumentNode::new("debug_perf_cpu_divider").widget(UiWidgetSpec::Divider))
        .child(section_header("debug_perf_cpu_header", "CPU"))
        .child(timing_header("debug_perf_stage_header"));

    for index in 0..ignit_ecs_bridge::GPU_STAGE_START {
        content = content.child(timing_row(
            "debug_perf_stage",
            index,
            &format!("debug_perf_series_{index}"),
        ));
    }

    content = content
        .child(UiDocumentNode::new("debug_perf_gpu_divider").widget(UiWidgetSpec::Divider))
        .child(section_header("debug_perf_gpu_header", "GPU"))
        .child(timing_header("debug_perf_gpu_stage_header"));

    for index in ignit_ecs_bridge::GPU_STAGE_START..ignit_ecs_bridge::TIMING_STAGES.len() {
        content = content.child(timing_row(
            "debug_perf_stage",
            index,
            &format!("debug_perf_series_{index}"),
        ));
    }

    content = content
        .child(UiDocumentNode::new("debug_perf_physics_divider").widget(UiWidgetSpec::Divider))
        .child(section_header("debug_perf_physics_header", "Physics"));

    for backend in [PhysicsBackend::TwoD, PhysicsBackend::ThreeD] {
        content = content.child(physics_note(
            &format!("debug_perf_physics_{}_summary", backend.key()),
            "Physics module is not installed.",
            true,
        ));
        content = content.child(physics_section(backend));
    }

    content = content
        .child(UiDocumentNode::new("debug_perf_divider").widget(UiWidgetSpec::Divider))
        .child(
            UiDocumentNode::new("debug_perf_console_row")
                .layout(UiLayout::row().height(28.0).gap(8.0))
                .child(
                    UiDocumentNode::new("debug_perf_console_label")
                        .layout(UiLayout {
                            flex_grow: 1.0,
                            ..Default::default()
                        })
                        .text("Log to console"),
                )
                .child(
                    UiDocumentNode::new("debug_perf_console")
                        .layout(UiLayout::default().size(40.0, 22.0))
                        .widget(UiWidgetSpec::Toggle { on: false }),
                ),
        )
        .child(
            UiDocumentNode::new("debug_perf_csv_row")
                .layout(UiLayout::row().height(28.0).gap(8.0))
                .child(
                    UiDocumentNode::new("debug_perf_csv_label")
                        .layout(UiLayout {
                            flex_grow: 1.0,
                            ..Default::default()
                        })
                        .text("CSV capture"),
                )
                .child(
                    UiDocumentNode::new("debug_perf_csv")
                        .layout(UiLayout::default().size(40.0, 22.0))
                        .widget(UiWidgetSpec::Toggle { on: false }),
                ),
        );

    let panel = UiDocumentNode::new(PANEL_ID)
        .layout(
            UiLayout::column()
                .width(440.0)
                .height(420.0)
                .absolute()
                .inset(ignit_ui::UiEdges {
                    left: ignit_ui::UiDimension::Length(40.0),
                    right: ignit_ui::UiDimension::Auto,
                    top: ignit_ui::UiDimension::Length(40.0),
                    bottom: ignit_ui::UiDimension::Auto,
                }),
        )
        .widget(UiWidgetSpec::FloatingWindow {
            title: "Performance".into(),
            open: true,
        })
        .style(UiStyle::default().class("panel"))
        .child(content);

    let mut root = UiDocumentNode::new(ROOT_ID)
        .layout(UiLayout::column().width_full().height_full())
        .style(UiStyle::default().visible(false))
        .child(toolbar())
        .child(panel)
        .child(console::build())
        .child(rendering::build(world))
        .child(animation::build())
        .child(audio::build())
        .child(ecs::build())
        .child(pipeline::build(world))
        .child(help_window());
    root.view = Some(UiView::new(1280.0, 720.0));

    ignit_ui::init(world);
    let handles = UiBuilder::new()
        .root(root)
        .root(mobile_root())
        .build(world)
        .ok()?;
    let root = handles.first()?.entity;
    let mobile = handles.get(1)?.entity;
    let panel = world
        .get_resource::<ignit_ui::UiForest>()?
        .find(&PANEL_ID.into())?;
    if let Some(store) = world.get_component_store_mut::<UiInteraction>() {
        for entity in [root, mobile] {
            store.get_mut_store().attach(
                entity.index,
                UiInteraction {
                    disabled: true,
                    ..Default::default()
                },
            );
        }
    }
    Some((root, panel))
}

/// Timestamps occasionally arrive as garbage after a GPU timestamp reset.
/// Keep the table readable instead of printing huge or non-finite values.
fn sane_ms(value: f64) -> Option<f32> {
    let value = value as f32;
    (value.is_finite() && value.abs() <= ignit_ecs_bridge::MAX_GPU_STAGE_MS as f32)
        .then_some(value.max(0.0))
}

/// Parses `debug_perf_series_<index>` into the stage index it toggles.
fn stage_series_action(name: &str) -> Option<usize> {
    name.strip_prefix("debug_perf_series_")
        .and_then(|value| value.parse().ok())
}

/// Parses `debug_perf_physics_<backend>_series_<index>` into a metric index.
fn physics_series_action(name: &str, prefix: &str) -> Option<usize> {
    name.strip_prefix(prefix)
        .and_then(|value| value.parse().ok())
}

fn metric_label(metric: GraphMetric) -> &'static str {
    match metric {
        GraphMetric::Last => "last",
        GraphMetric::Avg => "avg",
        GraphMetric::Min => "min",
        GraphMetric::Max => "max",
        GraphMetric::All => "all",
    }
}

fn metric_title(metric: GraphMetric) -> &'static str {
    match metric {
        GraphMetric::Last => "Last",
        GraphMetric::Avg => "Avg",
        GraphMetric::Min => "Min",
        GraphMetric::Max => "Max",
        GraphMetric::All => "All",
    }
}

fn chart_label(style: UiGraphStyle) -> &'static str {
    match style {
        UiGraphStyle::Bars => "Bars",
        UiGraphStyle::Line => "Line",
        UiGraphStyle::Area => "Area",
        UiGraphStyle::Scatter => "Scatter",
    }
}

/// One ready-to-paint graph.
struct GraphPlot {
    title: String,
    series: Vec<UiGraphSeries>,
    max: f32,
    axis: String,
    y_labels: Vec<String>,
    x_labels: Vec<String>,
    show_legend: bool,
}

/// Builds the plotted series for one graph.
///
/// The graph window comes from [`DebugUiState::graph_window_secs`]. Metrics
/// use a fixed one-second rolling window per retained frame; `All` draws the
/// four statistics as separate series.
#[cfg(test)]
fn graph_plot(
    timings: &FrameTimings,
    series: GraphSeries,
    metric: GraphMetric,
    window_secs: f64,
    style: UiGraphStyle,
) -> GraphPlot {
    graph_plot_view(
        &TimingView::frame(timings),
        series,
        metric,
        window_secs,
        style,
    )
}

fn graph_plot_view(
    view: &TimingView,
    series: GraphSeries,
    metric: GraphMetric,
    window_secs: f64,
    style: UiGraphStyle,
) -> GraphPlot {
    let start = view.window_start(series, window_secs);
    let pairs = view.pairs(series, start);
    let times = pairs.iter().map(|(time, _)| *time).collect::<Vec<_>>();
    let values = pairs.iter().map(|(_, value)| *value).collect::<Vec<_>>();
    let buckets = time_buckets(&times);

    let plotted = match metric {
        GraphMetric::Last => vec![health_series(
            series,
            bucket_values(&values, &buckets, Downsample::Max),
            LAST_COLOR,
        )],
        GraphMetric::Avg => {
            let (average, _, _) = rolling_stats(&times, &values, ROLLING_WINDOW_SECS);
            vec![health_series(
                series,
                bucket_values(&average, &buckets, Downsample::Mean),
                AVG_COLOR,
            )]
        }
        GraphMetric::Min => {
            let (_, minimum, _) = rolling_stats(&times, &values, ROLLING_WINDOW_SECS);
            vec![health_series(
                series,
                bucket_values(&minimum, &buckets, Downsample::Min),
                MIN_COLOR,
            )]
        }
        GraphMetric::Max => {
            let (_, _, maximum) = rolling_stats(&times, &values, ROLLING_WINDOW_SECS);
            vec![health_series(
                series,
                bucket_values(&maximum, &buckets, Downsample::Max),
                MAX_COLOR,
            )]
        }
        GraphMetric::All => {
            let (average, minimum, maximum) = rolling_stats(&times, &values, ROLLING_WINDOW_SECS);
            vec![
                fixed_series(
                    bucket_values(&values, &buckets, Downsample::Max),
                    ALL_LAST_COLOR,
                ),
                health_series(
                    series,
                    bucket_values(&average, &buckets, Downsample::Mean),
                    AVG_COLOR,
                ),
                fixed_series(
                    bucket_values(&minimum, &buckets, Downsample::Min),
                    ALL_MIN_COLOR,
                ),
                fixed_series(
                    bucket_values(&maximum, &buckets, Downsample::Max),
                    ALL_MAX_COLOR,
                ),
            ]
        }
    };

    let max = graph_axis_max(graph_peak(&plotted, style));
    let unit = graph_unit(series);
    let y_labels = vec![
        format!("0 {unit}"),
        format!("{} {unit}", format_axis_value(max * 0.5)),
        format!("{} {unit}", format_axis_value(max)),
    ];

    GraphPlot {
        title: format!("{} ({})", series_name(series), metric_title(metric)),
        series: plotted,
        max,
        axis: format!(
            "0 {unit} — {} {unit} · last {} s",
            format_axis_value(max),
            format_seconds(window_secs as f32)
        ),
        y_labels,
        x_labels: time_tick_labels(window_secs),
        show_legend: matches!(metric, GraphMetric::All),
    }
}

/// Chooses a readable 1/5/10/15-second tick step and returns labels relative
/// to the newest sample.
fn time_tick_labels(window_secs: f64) -> Vec<String> {
    let window_secs = window_secs.max(0.0);
    let step = match window_secs {
        value if value <= 5.0 => 1.0,
        value if value <= 15.0 => 5.0,
        value if value <= 30.0 => 10.0,
        _ => 15.0,
    };

    let mut labels = Vec::new();
    let mut offset = 0.0;
    while offset < window_secs - 1.0e-6 {
        let remaining = window_secs - offset;
        labels.push(format!("-{}s", format_seconds(remaining as f32)));
        offset += step;
    }
    labels.push("now".to_string());
    labels
}

/// A robust peak for the axis. Multi-series Line/Area graphs stack, so they use
/// the cumulative total; the 98th percentile keeps one noisy frame from
/// rescaling the whole graph.
fn graph_peak(series: &[UiGraphSeries], style: UiGraphStyle) -> f32 {
    let stacked = series.len() > 1 && matches!(style, UiGraphStyle::Line | UiGraphStyle::Area);
    if stacked {
        let samples = series
            .iter()
            .map(|series| series.values.len())
            .max()
            .unwrap_or(0);
        let mut totals = vec![0.0f32; samples];
        for series in series {
            for (index, value) in series.values.iter().enumerate() {
                if value.is_finite() && *value >= 0.0 {
                    totals[index] += *value;
                }
            }
        }
        robust_peak(totals)
    } else {
        robust_peak(
            series
                .iter()
                .flat_map(|series| series.values.iter().copied()),
        )
    }
}

fn robust_peak(values: impl IntoIterator<Item = f32>) -> f32 {
    let mut values = values
        .into_iter()
        .filter(|value| value.is_finite() && *value >= 0.0)
        .collect::<Vec<_>>();
    if values.is_empty() {
        return 0.0;
    }
    values.sort_by(f32::total_cmp);
    let index = ((values.len() - 1) as f32 * 0.98).floor() as usize;
    values[index]
}

fn graph_unit(series: GraphSeries) -> &'static str {
    if matches!(series, GraphSeries::Fps) {
        "fps"
    } else {
        "ms"
    }
}

/// Rounds an axis maximum up to a readable 1/1.5/2/... step so small frame
/// changes do not rescale the graph on every refresh.
fn graph_axis_max(peak: f32) -> f32 {
    let target = (peak * 1.1).max(1.0);
    let magnitude = 10f32.powf(target.log10().floor());
    let normalized = target / magnitude;
    let step = [1.0, 1.2, 1.5, 2.0, 2.5, 3.0, 4.0, 5.0, 6.0, 8.0, 10.0]
        .into_iter()
        .find(|step| normalized <= *step)
        .unwrap_or(10.0);
    (step * magnitude).max(1.0)
}

fn format_axis_value(value: f32) -> String {
    if value >= 100.0 {
        format!("{value:.0}")
    } else if value >= 10.0 {
        format!("{value:.1}")
    } else {
        format!("{value:.2}")
    }
}

fn fixed_series(values: Vec<f32>, color: [f32; 4]) -> UiGraphSeries {
    UiGraphSeries::new(values, color)
}

fn health_series(series: GraphSeries, values: Vec<f32>, fallback: [f32; 4]) -> UiGraphSeries {
    let colors = values
        .iter()
        .map(|value| graph_health_color(series, *value))
        .collect();
    UiGraphSeries::new(values, fallback).with_colors(colors)
}

/// The same good/warn/bad limits the table uses.
fn graph_health_color(series: GraphSeries, value: f32) -> [f32; 4] {
    if !value.is_finite() {
        return BAD_COLOR;
    }

    let (good, warn, higher_is_better) = match series {
        GraphSeries::Fps => (60.0, 30.0, true),
        GraphSeries::Cdt => (1000.0 / 60.0, 1000.0 / 30.0, false),
        GraphSeries::Stage(index) => {
            if index >= ignit_ecs_bridge::GPU_STAGE_START {
                (2.0, 4.0, false)
            } else {
                (1.0, 2.0, false)
            }
        }
        GraphSeries::Physics2D(_) | GraphSeries::Physics3D(_) => (2.0, 4.0, false),
    };

    if higher_is_better {
        if value >= good {
            GOOD_COLOR
        } else if value >= warn {
            WARN_COLOR
        } else {
            BAD_COLOR
        }
    } else if value <= good {
        GOOD_COLOR
    } else if value <= warn {
        WARN_COLOR
    } else {
        BAD_COLOR
    }
}

fn series_name(series: GraphSeries) -> String {
    match series {
        GraphSeries::Fps => "FPS".to_string(),
        GraphSeries::Cdt => "Frame time".to_string(),
        GraphSeries::Stage(index) => ignit_ecs_bridge::TIMING_STAGES
            .get(index)
            .copied()
            .unwrap_or("stage")
            .to_string(),
        GraphSeries::Physics2D(index) => {
            format!("Physics 2D · {}", physics_metric_label(index))
        }
        GraphSeries::Physics3D(index) => {
            format!("Physics 3D · {}", physics_metric_label(index))
        }
    }
}

fn physics_metric_label(index: usize) -> &'static str {
    PhysicsTimingMetric::ALL
        .get(index)
        .copied()
        .map_or("physics", PhysicsTimingMetric::label)
}

/// A borrowed view of every timing source the Performance panel can plot.
struct TimingView<'a> {
    frame: Option<&'a FrameTimings>,
    physics_2d: Option<&'a PhysicsTimingHistory>,
    physics_3d: Option<&'a PhysicsTimingHistory>,
}

impl<'a> TimingView<'a> {
    #[cfg(test)]
    fn frame(timings: &'a FrameTimings) -> Self {
        Self {
            frame: Some(timings),
            physics_2d: None,
            physics_3d: None,
        }
    }

    fn window_start(&self, series: GraphSeries, seconds: f64) -> usize {
        match series {
            GraphSeries::Stage(_) | GraphSeries::Fps | GraphSeries::Cdt => self
                .frame
                .map_or(0, |timings| timings.window_start(seconds)),
            GraphSeries::Physics2D(_) => self
                .physics_2d
                .map_or(0, |history| history.window_start(seconds)),
            GraphSeries::Physics3D(_) => self
                .physics_3d
                .map_or(0, |history| history.window_start(seconds)),
        }
    }

    fn pairs(&self, series: GraphSeries, start: usize) -> Vec<(f64, f32)> {
        match series {
            GraphSeries::Stage(index) => {
                let Some(timings) = self.frame else {
                    return Vec::new();
                };
                let times = timings.history_times();
                timings
                    .history()
                    .iter()
                    .zip(times.iter())
                    .skip(start)
                    .filter_map(|(frame, time)| {
                        let value = *frame.get(index)? as f32;
                        sane_graph_value(value).map(|value| (*time, value))
                    })
                    .collect()
            }
            GraphSeries::Cdt => {
                let Some(timings) = self.frame else {
                    return Vec::new();
                };
                let times = timings.history_times();
                timings
                    .cdt_history()
                    .iter()
                    .zip(times.iter())
                    .skip(start)
                    .filter_map(|(value, time)| {
                        sane_graph_value(*value).map(|value| (*time, value))
                    })
                    .collect()
            }
            GraphSeries::Fps => {
                let Some(timings) = self.frame else {
                    return Vec::new();
                };
                let times = timings.history_times();
                timings
                    .cdt_history()
                    .iter()
                    .zip(times.iter())
                    .skip(start)
                    .filter_map(|(&cdt, time)| {
                        if cdt > 0.0 && cdt.is_finite() {
                            sane_graph_value(1000.0 / cdt).map(|value| (*time, value))
                        } else {
                            None
                        }
                    })
                    .collect()
            }
            GraphSeries::Physics2D(index) => physics_pairs(self.physics_2d, index, start),
            GraphSeries::Physics3D(index) => physics_pairs(self.physics_3d, index, start),
        }
    }
}

fn physics_pairs(
    history: Option<&PhysicsTimingHistory>,
    index: usize,
    start: usize,
) -> Vec<(f64, f32)> {
    let Some(history) = history else {
        return Vec::new();
    };

    history
        .history()
        .iter()
        .zip(history.history_times().iter())
        .skip(start)
        .filter_map(|(values, time)| {
            let value = *values.get(index)?;
            sane_graph_value(value).map(|value| (*time, value))
        })
        .collect()
}

type TimingRow = (String, String, [f32; 4], bool);

#[derive(Clone, Copy)]
enum PhysicsBackend {
    TwoD,
    ThreeD,
}

impl PhysicsBackend {
    fn key(self) -> &'static str {
        match self {
            Self::TwoD => "2d",
            Self::ThreeD => "3d",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::TwoD => "2D",
            Self::ThreeD => "3D",
        }
    }

    fn series(self, metric: usize) -> GraphSeries {
        match self {
            Self::TwoD => GraphSeries::Physics2D(metric),
            Self::ThreeD => GraphSeries::Physics3D(metric),
        }
    }
}

fn timing_rows_from_frame(
    timings: &FrameTimings,
    graph_series: &BTreeSet<GraphSeries>,
    window_secs: f64,
) -> Vec<TimingRow> {
    let start = timings.window_start(window_secs);
    let times = timings.history_times();
    let history = timings.history();
    timings
        .samples()
        .iter()
        .enumerate()
        .map(|(index, sample)| {
            let (last, avg, max) = windowed_timing_stats_f64(
                history.iter().skip(start).zip(times.iter().skip(start)),
                |frame| frame.get(index).copied(),
            )
            .unwrap_or((sample.last_ms, sample.avg_ms, sample.max_ms));
            let (value, color) = timing_row_values(last, avg, max, || {
                graph_health_color(GraphSeries::Stage(index), last as f32)
            });
            let pinned = graph_series.contains(&GraphSeries::Stage(index));
            (sample.name.to_string(), value, color, pinned)
        })
        .collect()
}

fn timing_rows_from_physics(
    history: Option<&PhysicsTimingHistory>,
    backend: PhysicsBackend,
    graph_series: &BTreeSet<GraphSeries>,
    window_secs: f64,
) -> Vec<TimingRow> {
    let Some(history) = history else {
        return Vec::new();
    };
    let start = history.window_start(window_secs);
    let times = history.history_times();
    let frames = history.history();
    PhysicsTimingMetric::ALL
        .iter()
        .enumerate()
        .map(|(index, metric)| {
            let sample = history.samples().get(index).copied().unwrap_or_default();
            let (last, avg, max) = windowed_timing_stats_f32(
                frames.iter().skip(start).zip(times.iter().skip(start)),
                |frame| frame.get(index).copied(),
            )
            .unwrap_or((
                sample.last_ms as f64,
                sample.avg_ms as f64,
                sample.max_ms as f64,
            ));
            let series = backend.series(index);
            let (value, color) =
                timing_row_values(last, avg, max, || graph_health_color(series, last as f32));
            let pinned = graph_series.contains(&series);
            (metric.label().to_string(), value, color, pinned)
        })
        .collect()
}

/// Last, mean, and maximum of one `f64` metric over the retained graph frames
/// inside the selected time window.
///
/// Returns `None` when no usable history exists, letting callers fall back to
/// the accumulated sample statistics. This keeps early start-up spikes from
/// pinning the table's average or maximum forever.
fn windowed_timing_stats_f64<'a>(
    samples: impl Iterator<Item = (&'a Vec<f64>, &'a f64)>,
    value: impl Fn(&[f64]) -> Option<f64>,
) -> Option<(f64, f64, f64)> {
    let mut count = 0u64;
    let mut sum = 0.0;
    let mut last = 0.0;
    let mut max = 0.0;
    for (frame, _) in samples {
        let Some(sample) = value(frame).filter(|sample| sample.is_finite() && *sample >= 0.0)
        else {
            continue;
        };
        last = sample;
        sum += sample;
        max = if count == 0 { sample } else { max.max(sample) };
        count += 1;
    }
    (count > 0).then_some((last, sum / count as f64, max))
}

fn windowed_timing_stats_f32<'a>(
    samples: impl Iterator<Item = (&'a Vec<f32>, &'a f64)>,
    value: impl Fn(&[f32]) -> Option<f32>,
) -> Option<(f64, f64, f64)> {
    let mut count = 0u64;
    let mut sum = 0.0;
    let mut last = 0.0;
    let mut max = 0.0;
    for (frame, _) in samples {
        let Some(sample) = value(frame)
            .map(f64::from)
            .filter(|sample| sample.is_finite() && *sample >= 0.0)
        else {
            continue;
        };
        last = sample;
        sum += sample;
        max = if count == 0 { sample } else { max.max(sample) };
        count += 1;
    }
    (count > 0).then_some((last, sum / count as f64, max))
}

fn timing_row_values(
    last: f64,
    avg: f64,
    max: f64,
    color: impl FnOnce() -> [f32; 4],
) -> (String, [f32; 4]) {
    match (sane_ms(last), sane_ms(avg), sane_ms(max)) {
        (Some(last), Some(avg), Some(max)) => {
            (format!("{last:>6.2}  {avg:>6.2}  {max:>6.2}"), color())
        }
        _ => ("     --      --      --".to_string(), BAD_COLOR),
    }
}

fn sane_graph_value(value: f32) -> Option<f32> {
    (value.is_finite() && (0.0..=MAX_GRAPH_VALUE).contains(&value)).then_some(value)
}

#[derive(Clone, Copy)]
enum Downsample {
    Mean,
    Min,
    Max,
}

/// Splits the selected history into at most [`MAX_GRAPH_SAMPLES`] buckets with
/// equal *time* spans. Every metric and every `All` series uses these same
/// ranges, so a spike lands at the same horizontal position in each graph.
fn time_buckets(times: &[f64]) -> Vec<(usize, usize)> {
    let len = times.len();
    if len == 0 {
        return Vec::new();
    }
    if len <= MAX_GRAPH_SAMPLES {
        return (0..len).map(|index| (index, index + 1)).collect();
    }

    let first = times[0];
    let last = times[len - 1];
    let span = (last - first).max(f64::EPSILON);
    let mut buckets = Vec::with_capacity(MAX_GRAPH_SAMPLES);
    let mut start = 0usize;
    for bucket in 1..=MAX_GRAPH_SAMPLES {
        let cutoff = first + span * bucket as f64 / MAX_GRAPH_SAMPLES as f64;
        let mut end = if bucket == MAX_GRAPH_SAMPLES {
            len
        } else {
            times.partition_point(|time| *time < cutoff)
        };
        end = end.max(start + 1).min(len);
        buckets.push((start, end));
        start = end;
        if start >= len {
            break;
        }
    }

    buckets
}

fn bucket_values(values: &[f32], buckets: &[(usize, usize)], mode: Downsample) -> Vec<f32> {
    buckets
        .iter()
        .map(|(start, end)| {
            let slice = &values[*start..*end];
            match mode {
                Downsample::Mean => slice.iter().copied().sum::<f32>() / slice.len().max(1) as f32,
                Downsample::Min => slice.iter().copied().fold(f32::INFINITY, f32::min),
                Downsample::Max => slice.iter().copied().fold(f32::NEG_INFINITY, f32::max),
            }
        })
        .collect()
}

/// Rolling mean/min/max over a time window, one sample per input frame.
fn rolling_stats(
    times: &[f64],
    values: &[f32],
    window_secs: f64,
) -> (Vec<f32>, Vec<f32>, Vec<f32>) {
    let len = times.len().min(values.len());
    let mut average = Vec::with_capacity(len);
    let mut minimum = Vec::with_capacity(len);
    let mut maximum = Vec::with_capacity(len);

    if len == 0 {
        return (average, minimum, maximum);
    }

    let window = window_secs.max(0.0);
    let mut start = 0usize;
    let mut sum = 0.0f64;
    let mut min_queue = VecDeque::new();
    let mut max_queue = VecDeque::new();

    for index in 0..len {
        sum += values[index] as f64;

        while start < index && times[index] - times[start] > window {
            sum -= values[start] as f64;
            start += 1;
        }

        while min_queue.front().is_some_and(|front| *front < start) {
            min_queue.pop_front();
        }
        while max_queue.front().is_some_and(|front| *front < start) {
            max_queue.pop_front();
        }

        while min_queue
            .back()
            .is_some_and(|back| values[*back] >= values[index])
        {
            min_queue.pop_back();
        }
        min_queue.push_back(index);

        while max_queue
            .back()
            .is_some_and(|back| values[*back] <= values[index])
        {
            max_queue.pop_back();
        }
        max_queue.push_back(index);

        let count = (index - start + 1) as f64;
        average.push((sum / count) as f32);
        minimum.push(values[min_queue.front().copied().unwrap_or(index)]);
        maximum.push(values[max_queue.front().copied().unwrap_or(index)]);
    }

    (average, minimum, maximum)
}

fn graph_legend(slot: usize) -> UiDocumentNode {
    let mut row = UiDocumentNode::new(format!("debug_perf_graph_legend_{slot}"))
        .layout(
            UiLayout::row()
                .width_full()
                .height(16.0)
                .gap(12.0)
                .align_items(ignit_ui::UiAlign::Center)
                .shrink(0.0),
        )
        .style(UiStyle::default().visible(false));
    for (index, (label, color)) in ALL_LEGEND.into_iter().enumerate() {
        row = row.child(
            UiDocumentNode::new(format!("debug_perf_graph_legend_{slot}_item_{index}"))
                .layout(
                    UiLayout::row()
                        .height(14.0)
                        .gap(4.0)
                        .align_items(ignit_ui::UiAlign::Center)
                        .shrink(0.0),
                )
                .child(
                    UiDocumentNode::new(format!("debug_perf_graph_legend_{slot}_swatch_{index}"))
                        .layout(UiLayout::default().size(10.0, 10.0).shrink(0.0))
                        .style(UiStyle::default().background(ignit_ui::UiColor::Rgba(color))),
                )
                .child(
                    UiDocumentNode::new(format!("debug_perf_graph_legend_{slot}_label_{index}"))
                        .text(label)
                        .style(small_style(true)),
                ),
        );
    }
    row
}

fn small_style(muted: bool) -> UiStyle {
    UiStyle::default().padding_text(ignit_ui::UiTextStyle {
        size: 11.0,
        color: if muted {
            ignit_ui::UiColor::token("text_muted")
        } else {
            ignit_ui::UiColor::token("text")
        },
        wrap: ignit_ui::UiTextWrap::NoWrap,
        ..Default::default()
    })
}

fn physics_note(id: &str, text: &str, visible: bool) -> UiDocumentNode {
    UiDocumentNode::new(id)
        .text(text)
        .style(
            UiStyle::default()
                .visible(visible)
                .padding_text(ignit_ui::UiTextStyle {
                    size: 10.0,
                    color: ignit_ui::UiColor::token("text_muted"),
                    ..Default::default()
                }),
        )
}

fn section_header(id: &str, text: &str) -> UiDocumentNode {
    UiDocumentNode::new(id)
        .text(text)
        .style(UiStyle::default().padding_text(ignit_ui::UiTextStyle {
            size: 12.0,
            weight: 600,
            ..Default::default()
        }))
}

fn timing_header(id: &str) -> UiDocumentNode {
    UiDocumentNode::new(id)
        .layout(
            UiLayout::row()
                .width_full()
                .height(16.0)
                .gap(4.0)
                .shrink(0.0),
        )
        .child(
            UiDocumentNode::new(format!("{id}_name"))
                .layout(UiLayout::default().width_percent(38.0))
                .text("Metric")
                .style(small_style(true)),
        )
        .child(
            UiDocumentNode::new(format!("{id}_values"))
                .layout(UiLayout {
                    flex_grow: 1.0,
                    ..Default::default()
                })
                .text("last      avg      max")
                .style(small_style(true)),
        )
}

fn timing_row(prefix: &str, index: usize, action: &str) -> UiDocumentNode {
    let action = UiAction::new(action);
    UiDocumentNode::new(format!("{prefix}_row_{index}"))
        .layout(
            UiLayout::row()
                .width_full()
                .height(16.0)
                .gap(4.0)
                .shrink(0.0),
        )
        .child(
            UiDocumentNode::new(format!("{prefix}_name_{index}"))
                .layout(UiLayout::default().width_percent(38.0))
                .text("--")
                .style(small_style(true))
                .action(action.clone()),
        )
        .child(
            UiDocumentNode::new(format!("{prefix}_value_{index}"))
                .layout(UiLayout {
                    flex_grow: 1.0,
                    ..Default::default()
                })
                .text("--")
                .style(small_style(false))
                .action(action.clone()),
        )
        .action(action)
        .focusable()
}

fn physics_section(backend: PhysicsBackend) -> UiDocumentNode {
    let prefix = format!("debug_perf_physics_{}", backend.key());
    let mut block = UiDocumentNode::new(format!("{prefix}_table"))
        .layout(UiLayout::column().width_full().gap(2.0))
        .style(UiStyle::default().visible(false));

    block = block
        .child(physics_note(&format!("{prefix}_work"), "", true))
        .child(timing_header(&format!("{prefix}_header")));

    for index in 0..PhysicsTimingMetric::COUNT {
        block = block.child(timing_row(
            &prefix,
            index,
            &format!("{prefix}_series_{index}"),
        ));
    }

    block
}

fn toolbar() -> UiDocumentNode {
    let mut row = UiDocumentNode::new("debug_next_toolbar")
        .layout(
            UiLayout::row()
                .width_full()
                .height(28.0)
                .padding(4.0)
                .gap(4.0)
                .align_items(ignit_ui::UiAlign::Center),
        )
        .style(
            UiStyle::default()
                .background(ignit_ui::UiColor::Rgba([0.07, 0.08, 0.12, 0.96]))
                .padding_text(ignit_ui::UiTextStyle {
                    size: 11.0,
                    wrap: ignit_ui::UiTextWrap::NoWrap,
                    ..Default::default()
                }),
        )
        .child(
            UiDocumentNode::new("debug_toolbar_label")
                .layout(UiLayout::default().width(84.0))
                .text("Debug UI"),
        );
    for (id, label, action, width) in [
        (
            "debug_toolbar_perf",
            "Performance",
            "debug_toggle_perf",
            116.0,
        ),
        ("debug_toolbar_ecs", "ECS", "debug_toggle_ecs", 56.0),
        (
            "debug_toolbar_console",
            "Console",
            "debug_toggle_console",
            92.0,
        ),
        (
            "debug_toolbar_rendering",
            "Rendering",
            "debug_toggle_rendering",
            100.0,
        ),
        (
            "debug_toolbar_animation",
            "Animation",
            "debug_toggle_animation",
            100.0,
        ),
        ("debug_toolbar_audio", "Audio", "debug_toggle_audio", 64.0),
        ("debug_toolbar_help", "Keys", "debug_toggle_help", 52.0),
    ] {
        row = row.child(
            UiDocumentNode::new(id)
                .layout(
                    UiLayout::row()
                        .size(width, 22.0)
                        .justify(ignit_ui::UiJustify::Center)
                        .align_items(ignit_ui::UiAlign::Center),
                )
                .widget(UiWidgetSpec::Button {
                    label: label.into(),
                })
                .action(UiAction::new(action))
                .focusable()
                .style(UiStyle::default().class("panel"))
                .child(UiDocumentNode::new(format!("{id}_label")).text(label)),
        );
    }
    row = row.child(
        UiDocumentNode::new("debug_toolbar_spacer").layout(UiLayout {
            flex_grow: 1.0,
            height: ignit_ui::UiDimension::Length(1.0),
            ..Default::default()
        }),
    );
    row.child(
        UiDocumentNode::new("debug_toolbar_hide")
            .layout(
                UiLayout::row()
                    .size(64.0, 22.0)
                    .justify(ignit_ui::UiJustify::Center)
                    .align_items(ignit_ui::UiAlign::Center),
            )
            .widget(UiWidgetSpec::Button {
                label: "Hide".into(),
            })
            .action(UiAction::new("debug_hide_all"))
            .focusable()
            .style(UiStyle::default().class("panel"))
            .child(UiDocumentNode::new("debug_toolbar_hide_label").text("Hide")),
    )
}

fn refresh_performance(world: &mut World, update_graphs: bool) {
    let fps = world.get_resource::<FpsStats>().map_or(0.0, |stats| {
        if stats.fps > 0 {
            stats.fps as f32
        } else if stats.cycle_delta_time > 0.0 {
            (1.0 / stats.cycle_delta_time) as f32
        } else {
            0.0
        }
    });
    let frame_ms = world
        .get_resource::<FpsStats>()
        .map_or(0.0, |stats| stats.cycle_delta_time as f32 * 1000.0);
    set_text(
        world,
        "debug_perf_fps",
        format!("FPS: {fps:.1}  ({frame_ms:.2} ms)"),
    );

    set_text(
        world,
        "debug_perf_frame",
        format!("Frame: {frame_ms:.2} ms"),
    );

    let (graph_series, metric, window_secs, mut chart_style) = world
        .get_resource::<DebugUiState>()
        .map(|state| {
            (
                state.graph_series.clone(),
                state.graph_metric,
                state.graph_window_secs as f64,
                state.graph_style,
            )
        })
        .unwrap_or_default();
    let chart_index = CHART_STYLES
        .iter()
        .position(|style| *style == chart_style)
        .unwrap_or(0);
    poll_chart_dropdown(world, chart_index);
    if let Some(state) = world.get_resource::<DebugUiState>() {
        chart_style = state.graph_style;
    }

    let (plots, rows, physics_2d_rows, physics_3d_rows, physics_2d_text, physics_3d_text) = {
        let timings = world.get_resource::<FrameTimings>();
        let physics_2d = world.get_resource::<PhysicsDiagnostics2D>();
        let physics_3d = world.get_resource::<PhysicsDiagnostics3D>();

        let physics_2d = physics_2d.as_deref();
        let physics_3d = physics_3d.as_deref();
        let view = TimingView {
            frame: timings.as_deref(),
            physics_2d: physics_2d.map(|diagnostics| &diagnostics.history),
            physics_3d: physics_3d.map(|diagnostics| &diagnostics.history),
        };

        let plots = if update_graphs {
            graph_series
                .iter()
                .copied()
                .filter(|series| match series {
                    GraphSeries::Stage(index) => *index < ignit_ecs_bridge::TIMING_STAGES.len(),
                    GraphSeries::Physics2D(_) => physics_2d.is_some(),
                    GraphSeries::Physics3D(_) => physics_3d.is_some(),
                    GraphSeries::Fps | GraphSeries::Cdt => true,
                })
                .map(|series| graph_plot_view(&view, series, metric, window_secs, chart_style))
                .collect::<Vec<_>>()
        } else {
            Vec::new()
        };

        let rows = timings.as_deref().map_or_else(Vec::new, |timings| {
            timing_rows_from_frame(timings, &graph_series, window_secs)
        });
        let physics_2d_rows = timing_rows_from_physics(
            physics_2d.map(|diagnostics| &diagnostics.history),
            PhysicsBackend::TwoD,
            &graph_series,
            window_secs,
        );
        let physics_3d_rows = timing_rows_from_physics(
            physics_3d.map(|diagnostics| &diagnostics.history),
            PhysicsBackend::ThreeD,
            &graph_series,
            window_secs,
        );
        let physics_2d_text = physics_2d
            .map(|diagnostics| (diagnostics.counts_summary(), diagnostics.work_summary()));
        let physics_3d_text = physics_3d
            .map(|diagnostics| (diagnostics.counts_summary(), diagnostics.work_summary()));

        (
            plots,
            rows,
            physics_2d_rows,
            physics_3d_rows,
            physics_2d_text,
            physics_3d_text,
        )
    };

    set_slider(world, "debug_perf_window", window_secs as f32);
    set_text(
        world,
        "debug_perf_window_label",
        format!("window {}s", format_seconds(window_secs as f32)),
    );
    let metric_index = METRICS
        .iter()
        .position(|value| *value == metric)
        .unwrap_or(0);
    poll_metric_dropdown(world, metric_index);

    if update_graphs {
        for slot in 0..GRAPH_SLOTS {
            let slot_id = format!("debug_perf_graph_slot_{slot}");
            match plots.get(slot) {
                Some(plot) => {
                    set_text(
                        world,
                        &format!("debug_perf_graph_title_{slot}"),
                        format!("{} · {}", slot + 1, plot.title),
                    );
                    set_text(
                        world,
                        &format!("debug_perf_graph_axis_{slot}"),
                        plot.axis.clone(),
                    );
                    set_visible_by_id(
                        world,
                        &format!("debug_perf_graph_legend_{slot}"),
                        plot.show_legend,
                    );
                    set_graph(
                        world,
                        &format!("debug_perf_graph_{slot}"),
                        plot.series.clone(),
                        plot.max,
                        chart_style,
                        plot.y_labels.clone(),
                        plot.x_labels.clone(),
                    );
                    set_visible_by_id(world, &slot_id, true);
                }
                None => {
                    set_visible_by_id(world, &slot_id, false);
                    set_visible_by_id(world, &format!("debug_perf_graph_legend_{slot}"), false);
                }
            }
        }
        set_visible_by_id(world, "debug_perf_graph_empty", plots.is_empty());
    }

    set_row_highlight(
        world,
        "debug_perf_fps",
        graph_series.contains(&GraphSeries::Fps),
    );
    set_row_highlight(
        world,
        "debug_perf_frame",
        graph_series.contains(&GraphSeries::Cdt),
    );
    for (index, (name, value, color, pinned)) in rows.into_iter().enumerate() {
        let name = if pinned { format!("● {name}") } else { name };
        set_text(world, &format!("debug_perf_stage_name_{index}"), name);
        set_text(world, &format!("debug_perf_stage_value_{index}"), value);
        set_text_color(world, &format!("debug_perf_stage_value_{index}"), color);
        set_row_highlight(world, &format!("debug_perf_stage_row_{index}"), pinned);
    }

    apply_physics_rows(
        world,
        PhysicsBackend::TwoD,
        "PhysicsModule2D",
        physics_2d_rows,
        physics_2d_text,
    );
    apply_physics_rows(
        world,
        PhysicsBackend::ThreeD,
        "PhysicsModule3D",
        physics_3d_rows,
        physics_3d_text,
    );

    let config = world
        .get_resource::<PerformanceLogConfig>()
        .map(|config| *config)
        .unwrap_or_default();
    set_toggle(world, "debug_perf_console", config.console);
    set_toggle(world, "debug_perf_csv", config.csv);

    let panel_open = world
        .get_resource::<DebugUiState>()
        .map(|state| state.is_next_panel_visible(PanelId::Performance))
        .unwrap_or(false);
    let root = world.get_resource::<DebugUiRoot>().map(|root| *root);
    if let Some(root) = root {
        set_panel_open(world, root.panel, panel_open);
    }
}

fn apply_physics_rows(
    world: &mut World,
    backend: PhysicsBackend,
    module: &str,
    rows: Vec<TimingRow>,
    text: Option<(String, String)>,
) {
    let id = |part: &str| format!("debug_perf_physics_{}_{part}", backend.key());
    let installed = text.is_some();

    match text {
        Some((counts, work)) => {
            set_text(
                world,
                &id("summary"),
                format!("{} · {counts}", backend.label()),
            );
            set_text(world, &id("work"), work);
        }
        None => {
            set_text(world, &id("summary"), format!("{module} is not installed."));
        }
    }
    set_visible_by_id(world, &id("table"), installed);

    for (index, (name, value, color, pinned)) in rows.into_iter().enumerate() {
        let name = if pinned { format!("● {name}") } else { name };
        set_text(world, &id(&format!("name_{index}")), name);
        set_text(world, &id(&format!("value_{index}")), value);
        set_text_color(world, &id(&format!("value_{index}")), color);
        set_row_highlight(world, &id(&format!("row_{index}")), pinned);
    }
}

fn set_text(world: &mut World, id: &str, value: String) {
    let Some(entity) = world
        .get_resource::<ignit_ui::UiForest>()
        .and_then(|forest| forest.find(&id.into()))
    else {
        return;
    };
    let current = world
        .get_component_store::<UiText>()
        .and_then(|store| store.get_component(entity.index).cloned());
    let changed = current.is_none_or(|text| text.value != value);
    if changed {
        let _ = world.attach_component(&entity, UiText::new(value));
        mark_dirty(world, entity, UiDirty::TEXT | UiDirty::LAYOUT);
    }
}

fn set_toggle(world: &mut World, id: &str, on: bool) {
    let Some(entity) = world
        .get_resource::<ignit_ui::UiForest>()
        .and_then(|forest| forest.find(&id.into()))
    else {
        return;
    };
    let mut changed = false;
    if let Some(store) = world.get_component_store_mut::<UiWidget>()
        && let Some(widget) = store.get_mut_store().get_component_mut(entity.index)
        && let UiWidgetSpec::Toggle { on: value } = &mut widget.spec
        && *value != on
    {
        *value = on;
        changed = true;
    }
    if changed {
        mark_dirty(world, entity, UiDirty::PAINT);
    }
}

fn set_text_color(world: &mut World, id: &str, color: [f32; 4]) {
    let Some(entity) = world
        .get_resource::<ignit_ui::UiForest>()
        .and_then(|forest| forest.find(&id.into()))
    else {
        return;
    };
    let current = world
        .get_component_store::<UiStyle>()
        .and_then(|store| store.get_component(entity.index).cloned());
    let mut style = current.unwrap_or_default();
    style.text = Some(ignit_ui::UiTextStyle {
        size: 11.0,
        color: ignit_ui::UiColor::Rgba(color),
        wrap: ignit_ui::UiTextWrap::NoWrap,
        ..style.text.unwrap_or_default()
    });
    let _ = world.attach_component(&entity, style);
    mark_dirty(world, entity, UiDirty::PAINT | UiDirty::TEXT);
}

fn set_row_highlight(world: &mut World, id: &str, selected: bool) {
    let Some(entity) = world
        .get_resource::<ignit_ui::UiForest>()
        .and_then(|forest| forest.find(&id.into()))
    else {
        return;
    };
    let current = world
        .get_component_store::<UiStyle>()
        .and_then(|store| store.get_component(entity.index).cloned());
    let mut style = current.unwrap_or_default();
    let background = selected.then(|| ignit_ui::UiColor::rgba([0.28, 0.42, 0.68, 0.35]));
    if style.background == background {
        return;
    }
    style.background = background;
    let _ = world.attach_component(&entity, style);
    mark_dirty(world, entity, UiDirty::PAINT);
}

fn set_graph(
    world: &mut World,
    id: &str,
    series: Vec<UiGraphSeries>,
    max: f32,
    style: UiGraphStyle,
    y_labels: Vec<String>,
    x_labels: Vec<String>,
) {
    let Some(entity) = world
        .get_resource::<ignit_ui::UiForest>()
        .and_then(|forest| forest.find(&id.into()))
    else {
        return;
    };
    let mut changed = false;
    if let Some(store) = world.get_component_store_mut::<UiWidget>()
        && let Some(widget) = store.get_mut_store().get_component_mut(entity.index)
        && let UiWidgetSpec::Graph {
            series: current,
            max: current_max,
            style: current_style,
            y_labels: current_labels,
            x_labels: current_x_labels,
        } = &mut widget.spec
        && (*current != series
            || *current_max != max
            || *current_style != style
            || *current_labels != y_labels
            || *current_x_labels != x_labels)
    {
        *current = series;
        *current_max = max;
        *current_style = style;
        *current_labels = y_labels;
        *current_x_labels = x_labels;
        changed = true;
    }
    if changed {
        mark_dirty(world, entity, UiDirty::PAINT);
    }
}

fn set_slider(world: &mut World, id: &str, value: f32) {
    let Some(entity) = world
        .get_resource::<ignit_ui::UiForest>()
        .and_then(|forest| forest.find(&id.into()))
    else {
        return;
    };
    let mut changed = false;
    if let Some(store) = world.get_component_store_mut::<UiWidget>()
        && let Some(widget) = store.get_mut_store().get_component_mut(entity.index)
        && let UiWidgetSpec::Slider { value: current, .. } = &mut widget.spec
        && *current != value
    {
        *current = value;
        changed = true;
    }
    if changed {
        mark_dirty(world, entity, UiDirty::PAINT);
    }
}

fn poll_chart_dropdown(world: &mut World, expected: usize) {
    let Some(entity) = world
        .get_resource::<ignit_ui::UiForest>()
        .and_then(|forest| forest.find(&"debug_perf_chart".into()))
    else {
        return;
    };
    let selected = world
        .get_component_store::<UiWidget>()
        .and_then(|store| store.get_component(entity.index).cloned())
        .and_then(|widget| match widget.spec {
            UiWidgetSpec::Dropdown { selected, .. } => Some(selected),
            _ => None,
        });
    if let Some(selected) = selected
        && selected != expected
        && let Some(style) = CHART_STYLES.get(selected).copied()
    {
        crate::handle_debug_message_world(DebugMessage::SetGraphStyle(style), world);
    }
}

/// The dropdown owns its selection; dispatch when it no longer matches the
/// state, mirroring the other polled dropdowns in the new UI.
fn poll_metric_dropdown(world: &mut World, expected: usize) {
    let Some(entity) = world
        .get_resource::<ignit_ui::UiForest>()
        .and_then(|forest| forest.find(&"debug_perf_metric".into()))
    else {
        return;
    };
    let selected = world
        .get_component_store::<UiWidget>()
        .and_then(|store| store.get_component(entity.index).cloned())
        .and_then(|widget| match widget.spec {
            UiWidgetSpec::Dropdown { selected, .. } => Some(selected),
            _ => None,
        });
    if let Some(selected) = selected
        && selected != expected
        && let Some(metric) = METRICS.get(selected).copied()
    {
        crate::handle_debug_message_world(DebugMessage::SetGraphMetric(metric), world);
    }
}

fn set_visible_by_id(world: &mut World, id: &str, visible: bool) {
    if let Some(entity) = world
        .get_resource::<ignit_ui::UiForest>()
        .and_then(|forest| forest.find(&id.into()))
    {
        set_visible(world, entity, visible);
    }
}

/// Tells the renderer whether the pipeline overview panel is visible.
///
/// The atlas costs a handful of small passes, so it is only drawn while the
/// panel can actually show it.
fn sync_debug_overview(world: &mut World) {
    let visible = {
        let state = world.get_resource::<DebugUiState>();
        let dock = world.get_resource::<UiDockState>();
        state.is_some_and(|state| {
            state.next_visible && panel_needs_refresh(&state, dock.as_deref(), PanelId::Pipeline)
        })
    };
    if let Some(mut settings) = world.get_resource_mut::<RenderSettings>() {
        settings.debug_overview = visible;
    }
}

/// Whether a panel should refresh this frame.
///
/// A docked panel can be visible without its overlay flag being set, for
/// example when an editor restores a saved layout that already contains it.
/// Refresh from the host dock in that case so its controls stay live.
fn panel_needs_refresh(state: &DebugUiState, dock: Option<&UiDockState>, panel: PanelId) -> bool {
    if state.is_next_panel_visible(panel) {
        return true;
    }
    let Some(dock) = dock.filter(|dock| dock.enabled) else {
        return false;
    };
    dock.layout.contains(&UiId::from(panel_window_id(panel)))
}

pub(crate) fn panel_window_id(panel: PanelId) -> &'static str {
    match panel {
        PanelId::Performance => EDITOR_PANEL_IDS[0],
        PanelId::Console => EDITOR_PANEL_IDS[1],
        PanelId::Rendering => EDITOR_PANEL_IDS[2],
        PanelId::Animation => EDITOR_PANEL_IDS[3],
        PanelId::Ecs => EDITOR_PANEL_IDS[4],
        PanelId::Pipeline => EDITOR_PANEL_IDS[5],
        PanelId::Audio => EDITOR_PANEL_IDS[6],
    }
}

/// Turns panels off when their dock tab was closed.
///
/// The dock closes the window widget, but a panel that keeps its own
/// visibility flag would otherwise open it again as a floating window on the
/// next sync.
fn sync_dock_closed_panels(world: &mut World) {
    let closed: Vec<UiId> = world
        .get_resource::<UiDockState>()
        .map(|dock| dock.closed_windows().to_vec())
        .unwrap_or_default();
    for window in &closed {
        if window.as_str() == HELP_WINDOW_ID {
            if let Some(mut state) = world.get_resource_mut::<DebugUiState>() {
                state.help_visible = false;
            }
            continue;
        }
        let Some(panel) = panel_for_window(window) else {
            continue;
        };
        crate::handle_debug_message_world(DebugMessage::HideNextPanel(panel), world);
    }
}

fn panel_for_window(window: &UiId) -> Option<PanelId> {
    [
        PanelId::Performance,
        PanelId::Console,
        PanelId::Rendering,
        PanelId::Animation,
        PanelId::Ecs,
        PanelId::Pipeline,
        PanelId::Audio,
    ]
    .into_iter()
    .find(|panel| panel_window_id(*panel) == window.as_str())
}

/// Keeps every panel window aligned with the new overlay's panel flags.
///
/// Content refreshes are skipped for disabled panels, so window open/close
/// state cannot rely on each panel's own refresh running. This also runs while
/// the refresh interval is waiting, making toolbar toggles feel immediate.
fn sync_windows(world: &mut World) {
    for (panel, id) in [
        (PanelId::Performance, PANEL_ID),
        (PanelId::Console, console::WINDOW_ID),
        (PanelId::Rendering, rendering::WINDOW_ID),
        (PanelId::Animation, animation::WINDOW_ID),
        (PanelId::Ecs, ecs::WINDOW_ID),
        (PanelId::Pipeline, pipeline::WINDOW_ID),
        (PanelId::Audio, audio::WINDOW_ID),
    ] {
        let open = world
            .get_resource::<DebugUiState>()
            .is_some_and(|state| state.is_next_panel_visible(panel));
        if let Some(entity) = find(world, id) {
            set_panel_open(world, entity, open);
        }
    }
    let help_open = world
        .get_resource::<DebugUiState>()
        .is_some_and(|state| state.help_visible);
    if let Some(entity) = find(world, HELP_WINDOW_ID) {
        set_panel_open(world, entity, help_open);
    }
}

fn find(world: &World, id: &str) -> Option<Entity> {
    world
        .get_resource::<ignit_ui::UiForest>()
        .and_then(|forest| forest.find(&id.into()))
}

fn set_panel_open(world: &mut World, panel: Entity, open: bool) {
    let mut changed = false;
    let mut opened = false;
    if let Some(store) = world.get_component_store_mut::<UiWidget>()
        && let Some(widget) = store.get_mut_store().get_component_mut(panel.index)
        && let UiWidgetSpec::FloatingWindow { open: value, .. } = &mut widget.spec
        && *value != open
    {
        *value = open;
        changed = true;
        opened = open;
    }
    if changed {
        mark_dirty(world, panel, UiDirty::LAYOUT | UiDirty::PAINT);
    }
    if opened {
        raise_panel(world, panel);
    }
    // Keep the style in sync as well: once a widget is display:none it no
    // longer receives update_widgets work, so the open flag alone cannot
    // bring a closed window back.
    set_visible(world, panel, open);
}

/// Brings a newly opened panel above the other floating windows.
///
/// Panels are laid out at fixed starting positions and several overlap, so
/// enabling a panel from the toolbar must also raise it. Otherwise the window
/// opens underneath an already visible panel and appears to do nothing.
fn raise_panel(world: &mut World, panel: Entity) {
    let next = world
        .get_resource_mut::<ignit_ui::UiWindowOrder>()
        .map(|mut order| {
            order.next = order.next.saturating_add(10_000);
            order.next
        })
        .unwrap_or(10_000);

    let mut changed = false;
    if let Some(store) = world.get_component_store_mut::<UiWidget>()
        && let Some(widget) = store.get_mut_store().get_component_mut(panel.index)
        && widget.raise != next
    {
        widget.raise = next;
        changed = true;
    }
    if changed {
        mark_dirty(world, panel, UiDirty::LAYOUT);
    }
}

fn set_visible(world: &mut World, root: Entity, visible: bool) {
    // Docked panels are shown and hidden by the dock/tabs, not by the debug
    // overlay's floating-window visibility.
    if world
        .get_component_store::<ignit_ui::UiDocked>()
        .is_some_and(|store| store.get_component(root.index).is_some())
    {
        return;
    }
    let Some(mut style) = world
        .get_component_store::<UiStyle>()
        .and_then(|store| store.get_component(root.index).cloned())
    else {
        return;
    };
    if style.visible == Some(visible) {
        return;
    }
    style.visible = Some(visible);
    let _ = world.attach_component(&root, style);
    mark_dirty(world, root, UiDirty::LAYOUT | UiDirty::PAINT);
}

fn mark_dirty(world: &mut World, entity: Entity, dirty: UiDirty) {
    if let Some(store) = world.get_component_store_mut::<UiDirty>() {
        let store = store.get_mut_store();
        let next = store
            .get_component(entity.index)
            .copied()
            .unwrap_or_default()
            | dirty;
        store.attach(entity.index, next);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ignit_ecs_bridge::{FpsStats, PerformanceLogConfig};
    use ignit_physics::PhysicsDiagnostics;

    #[test]
    fn windows_follow_next_panel_flags_and_raise_when_opened() {
        let mut world = World::new();
        let mut state = DebugUiState::new(KeyCode::F1);
        state.next_visible = true;
        state.next_panels[PanelId::Performance.index()] = true;
        world.insert_resource(state);
        let _ = build_document(&mut world).expect("document");

        sync_windows(&mut world);

        let performance = find(&world, PANEL_ID).expect("performance window");
        let ecs = find(&world, ecs::WINDOW_ID).expect("ecs window");
        let performance_visible = world
            .get_component_store::<UiStyle>()
            .and_then(|store| store.get_component(performance.index).cloned())
            .and_then(|style| style.visible);
        let ecs_visible = world
            .get_component_store::<UiStyle>()
            .and_then(|store| store.get_component(ecs.index).cloned())
            .and_then(|style| style.visible);
        assert_eq!(performance_visible, Some(true));
        assert_eq!(ecs_visible, Some(false));

        world
            .get_resource_mut::<DebugUiState>()
            .unwrap()
            .next_panels[PanelId::Animation.index()] = true;
        sync_windows(&mut world);

        let animation = find(&world, animation::WINDOW_ID).expect("animation window");
        let animation_visible = world
            .get_component_store::<UiStyle>()
            .and_then(|store| store.get_component(animation.index).cloned())
            .and_then(|style| style.visible);
        assert_eq!(animation_visible, Some(true));

        let raise = |entity: Entity| {
            world
                .get_component_store::<UiWidget>()
                .and_then(|store| store.get_component(entity.index).map(|widget| widget.raise))
        };
        assert!(
            raise(animation) > raise(performance),
            "a newly opened panel must be raised above the existing window"
        );
    }

    #[test]
    fn panel_windows_map_back_to_panels() {
        for panel in [
            PanelId::Performance,
            PanelId::Console,
            PanelId::Rendering,
            PanelId::Animation,
            PanelId::Ecs,
            PanelId::Pipeline,
            PanelId::Audio,
        ] {
            assert_eq!(
                panel_for_window(&UiId::from(panel_window_id(panel))),
                Some(panel)
            );
        }
        assert_eq!(panel_for_window(&UiId::from("not_a_panel")), None);
    }

    #[test]
    fn closing_a_dock_tab_turns_the_panel_off() {
        let mut world = World::new();
        let mut state = DebugUiState::new(KeyCode::F1);
        state.next_visible = true;
        state.next_panels[PanelId::Rendering.index()] = true;
        world.insert_resource(state);

        let window = UiId::from(rendering::WINDOW_ID);
        let other = UiId::from("other_panel");
        let mut dock = UiDockState::default();
        dock.enabled = true;
        dock.layout = ignit_ui::UiDockLayout::new(ignit_ui::UiDockNode::tabs([
            window.clone(),
            other.clone(),
        ]));
        dock.regions = ignit_ui::UiDockRegions {
            leaves: vec![ignit_ui::UiDockRegion {
                path: Vec::new(),
                rect: ignit_ui::UiRect::new(0.0, 0.0, 400.0, 300.0),
                tabs: vec![window, other],
                active: 0,
                is_viewport: false,
                viewport_active: false,
            }],
            ..Default::default()
        };
        world.insert_resource(dock);

        let input = ignit_ui::UiInputState {
            pointer: ignit_ui::UiPoint::new(50.0, 10.0),
            middle_pressed: true,
            middle_down: true,
            ..Default::default()
        };
        ignit_ui::dock::interact(&mut world, &input);
        sync_dock_closed_panels(&mut world);

        let state = world.get_resource::<DebugUiState>().unwrap();
        assert!(
            !state.next_panels[PanelId::Rendering.index()],
            "a closed dock tab must turn its panel off"
        );
    }

    #[test]
    fn docked_panels_refresh_even_without_the_overlay_flag() {
        let mut world = World::new();
        let mut state = DebugUiState::new(KeyCode::F1);
        state.next_visible = false;
        state.next_panels = [false; crate::state::PANEL_COUNT];
        world.insert_resource(state);

        let mut dock = UiDockState::default();
        dock.enabled = true;
        dock.layout = ignit_ui::UiDockLayout::new(ignit_ui::UiDockNode::tabs([UiId::from(
            rendering::WINDOW_ID,
        )]));
        world.insert_resource(dock);

        let state = world.get_resource::<DebugUiState>().unwrap();
        let dock = world.get_resource::<UiDockState>().unwrap();
        assert!(panel_needs_refresh(
            &state,
            Some(&*dock),
            PanelId::Rendering
        ));
        assert!(!panel_needs_refresh(&state, Some(&*dock), PanelId::Ecs));
        assert!(!panel_needs_refresh(&state, None, PanelId::Rendering));
    }

    #[test]
    fn document_builds_with_a_hidden_performance_window() {
        let mut world = World::new();
        let (root, panel) = build_document(&mut world).expect("document");
        let forest = world.get_resource::<ignit_ui::UiForest>().unwrap();
        assert!(forest.find(&ROOT_ID.into()).is_some());
        assert!(forest.find(&PANEL_ID.into()).is_some());
        assert!(forest.find(&HELP_WINDOW_ID.into()).is_some());
        assert_eq!(forest.find(&ROOT_ID.into()), Some(root));
        assert_eq!(forest.find(&PANEL_ID.into()), Some(panel));
        let style = world
            .get_component_store::<UiStyle>()
            .unwrap()
            .get_component(root.index)
            .cloned()
            .unwrap();
        assert_eq!(style.visible, Some(false));
    }

    #[test]
    fn performance_panel_splits_engine_and_physics_sections() {
        let mut world = World::new();
        let _ = build_document(&mut world).expect("document");
        let forest = world.get_resource::<ignit_ui::UiForest>().unwrap();
        for id in [
            "debug_perf_cpu_header",
            "debug_perf_gpu_header",
            "debug_perf_physics_header",
            "debug_perf_physics_2d_table",
            "debug_perf_physics_3d_table",
            "debug_perf_stage_row_0",
        ] {
            assert!(forest.find(&id.into()).is_some(), "missing {id}");
        }
        assert!(
            forest
                .find(&format!("debug_perf_stage_row_{}", ignit_ecs_bridge::GPU_STAGE_START).into())
                .is_some(),
            "the GPU section must contain its first stage"
        );
        for metric in 0..PhysicsTimingMetric::COUNT {
            for backend in ["2d", "3d"] {
                let id = format!("debug_perf_physics_{backend}_row_{metric}");
                assert!(forest.find(&id.as_str().into()).is_some(), "missing {id}");
            }
        }
    }

    #[test]
    fn performance_panel_exposes_the_persisted_chart_dropdown() {
        let mut world = World::new();
        let mut state = DebugUiState::new(KeyCode::F1);
        state.graph_style = UiGraphStyle::Area;
        world.insert_resource(state);
        let _ = build_document(&mut world).expect("document");

        let chart = world
            .get_resource::<ignit_ui::UiForest>()
            .and_then(|forest| forest.find(&"debug_perf_chart".into()))
            .expect("chart dropdown");
        let spec = world
            .get_component_store::<UiWidget>()
            .and_then(|store| store.get_component(chart.index).cloned())
            .expect("chart widget");
        let UiWidgetSpec::Dropdown {
            options, selected, ..
        } = spec.spec
        else {
            panic!("chart selector is a dropdown");
        };
        assert_eq!(
            options,
            vec![
                "Bars".to_string(),
                "Line".into(),
                "Area".into(),
                "Scatter".into()
            ]
        );
        assert_eq!(selected, 2);

        let graph = world
            .get_resource::<ignit_ui::UiForest>()
            .and_then(|forest| forest.find(&"debug_perf_graph_0".into()))
            .expect("graph widget");
        let spec = world
            .get_component_store::<UiWidget>()
            .and_then(|store| store.get_component(graph.index).cloned())
            .expect("graph spec");
        assert!(matches!(
            spec.spec,
            UiWidgetSpec::Graph {
                style: UiGraphStyle::Area,
                ..
            }
        ));
    }

    #[test]
    fn performance_panel_refreshes_physics_rows() {
        let mut world = World::new();
        let _ = build_document(&mut world).expect("document");

        let snapshot = PhysicsDiagnostics {
            body_count: 3,
            collider_count: 4,
            substeps: 1,
            step_ms: 0.5,
            frame_ms: 0.8,
            ..Default::default()
        };
        let mut diagnostics = PhysicsDiagnostics2D::from(snapshot);
        diagnostics.history.record(&snapshot, 0.0, Some(10.0));
        world.insert_resource(diagnostics);

        refresh_performance(&mut world, false);

        let forest = world.get_resource::<ignit_ui::UiForest>().unwrap();
        let text_of = |id: &str| {
            let entity = forest.find(&id.into()).expect(id);
            world
                .get_component_store::<UiText>()
                .and_then(|store| store.get_component(entity.index).cloned())
                .map(|text| text.value)
                .unwrap_or_default()
        };

        assert!(text_of("debug_perf_physics_2d_summary").contains("3 bodies"));
        assert!(text_of("debug_perf_physics_2d_summary").contains("4 colliders"));
        assert_eq!(text_of("debug_perf_physics_2d_name_0"), "frame");
        assert!(text_of("debug_perf_physics_2d_value_0").contains("0.80"));

        let table = forest
            .find(&"debug_perf_physics_2d_table".into())
            .expect("2D physics table");
        let style = world
            .get_component_store::<UiStyle>()
            .and_then(|store| store.get_component(table.index).cloned())
            .expect("table style");
        assert_eq!(style.visible, Some(true));

        assert!(
            text_of("debug_perf_physics_3d_summary").contains("PhysicsModule3D is not installed")
        );
        let missing_table = forest
            .find(&"debug_perf_physics_3d_table".into())
            .expect("3D physics table");
        let style = world
            .get_component_store::<UiStyle>()
            .and_then(|store| store.get_component(missing_table.index).cloned())
            .expect("table style");
        assert_eq!(style.visible, Some(false));
    }

    #[test]
    fn performance_content_scrolls() {
        let mut world = World::new();
        let (root, _) = build_document(&mut world).expect("document");
        crate::handle_debug_message_world(DebugMessage::HideNextPanel(PanelId::Ecs), &mut world);
        crate::handle_debug_message_world(
            DebugMessage::HideNextPanel(PanelId::Animation),
            &mut world,
        );
        if let Some(entity) = find(&world, pipeline::WINDOW_ID) {
            set_panel_open(&mut world, entity, false);
        }
        set_visible(&mut world, root, true);
        let mut text = ignit_ui::UiFallbackTextMeasure;
        ignit_ui::update(&mut world, &mut text);
        let scroll = world
            .get_resource::<ignit_ui::UiForest>()
            .and_then(|forest| forest.find(&"debug_next_perf_scroll".into()))
            .expect("scroll entity");
        let computed = world
            .get_component_store::<ignit_ui::UiComputed>()
            .and_then(|store| store.get_component(scroll.index).copied())
            .expect("computed");
        let state = world
            .get_component_store::<ignit_ui::UiScroll>()
            .and_then(|store| store.get_component(scroll.index).copied())
            .expect("scroll state");
        assert!(
            state.content_size.height > state.viewport_size.height,
            "content {:?} viewport {:?}",
            state.content_size,
            state.viewport_size
        );

        world.insert_resource(ignit_ui::UiInputState {
            pointer: ignit_ui::UiPoint::new(
                computed.rect.x + computed.rect.width * 0.5,
                computed.rect.y + computed.rect.height * 0.5,
            ),
            wheel: ignit_ui::UiPoint::new(0.0, 60.0),
            ..Default::default()
        });
        ignit_ui::update(&mut world, &mut text);
        ignit_ui::update(&mut world, &mut text);
        let state = world
            .get_component_store::<ignit_ui::UiScroll>()
            .and_then(|store| store.get_component(scroll.index).copied())
            .expect("scroll state");
        assert!(state.offset.y > 0.0, "offset {:?}", state.offset);
    }

    #[test]
    fn floating_windows_clip_all_descendants_after_resize() {
        let mut world = World::new();
        let (root, _) = build_document(&mut world).expect("document");
        set_visible(&mut world, root, true);

        let windows = [
            ("debug_next_perf_window", "debug_next_perf_scroll"),
            ("debug_next_console_window", "debug_console_body"),
            ("debug_render_window", "debug_render_scroll"),
            ("debug_anim_window", "debug_anim_body"),
            ("debug_ecs_window", "debug_ecs_body"),
        ];

        for (window_id, _) in windows {
            let window = {
                let forest = world.get_resource::<ignit_ui::UiForest>().unwrap();
                forest.find(&window_id.into()).unwrap()
            };
            let mut layout = world
                .get_component_store::<ignit_ui::UiLayout>()
                .unwrap()
                .get_component(window.index)
                .cloned()
                .unwrap();
            layout.width = ignit_ui::UiDimension::Length(240.0);
            layout.height = ignit_ui::UiDimension::Length(160.0);
            world.attach_component(&window, layout).unwrap();
            mark_dirty(&mut world, window, UiDirty::LAYOUT | UiDirty::PAINT);
        }

        let mut text = ignit_ui::UiFallbackTextMeasure;
        ignit_ui::update(&mut world, &mut text);
        ignit_ui::update(&mut world, &mut text);

        let entities: Vec<_> = windows
            .iter()
            .map(|(window_id, descendant_id)| {
                let forest = world.get_resource::<ignit_ui::UiForest>().unwrap();
                (
                    *window_id,
                    *descendant_id,
                    forest.find(&(*window_id).into()).unwrap(),
                    forest.find(&(*descendant_id).into()).unwrap(),
                )
            })
            .collect();

        let nodes = world.get_component_store::<ignit_ui::UiNode>().unwrap();
        let computed = world.get_component_store::<ignit_ui::UiComputed>().unwrap();
        for (window_id, descendant_id, window, descendant) in entities {
            let window_computed = computed.get_component(window.index).unwrap();
            let window_rect = window_computed.rect;
            assert_eq!(window_rect.width, 240.0, "{window_id} width");
            assert_eq!(window_rect.height, 160.0, "{window_id} height");

            let descendant_computed = computed.get_component(descendant.index).unwrap();
            let clip = descendant_computed
                .clip
                .unwrap_or_else(|| panic!("{descendant_id} has no clip"));
            assert!(
                clip.is_empty() || window_rect.intersect(clip) == Some(clip),
                "{descendant_id} clip {clip:?} escapes {window_id} {window_rect:?}"
            );

            let mut clipped = 0;
            for entity in world.entities() {
                let mut cursor = entity;
                let mut inside = false;
                while let Some(parent) = nodes
                    .get_component(cursor.index)
                    .and_then(|node| node.parent)
                {
                    if parent == window {
                        inside = true;
                        break;
                    }
                    cursor = parent;
                }
                if !inside {
                    continue;
                }
                let Some(entity_computed) = computed.get_component(entity.index) else {
                    continue;
                };
                let Some(clip) = entity_computed.clip else {
                    continue;
                };
                clipped += 1;
                let node = nodes.get_component(entity.index).unwrap();
                assert!(
                    clip.is_empty() || window_rect.intersect(clip) == Some(clip),
                    "{} clip {clip:?} escapes {window_id} {window_rect:?}",
                    node.id.as_str()
                );
            }
            assert!(clipped > 0, "{window_id} has no clipped descendants");
        }
    }

    #[test]
    fn graph_actions_toggle_series_and_the_metric_dropdown_updates_state() {
        let mut world = World::new();
        world.insert_resource(DebugUiState::new(KeyCode::F1));
        let (_, panel) = build_document(&mut world).expect("document");
        let stage = world
            .get_resource::<ignit_ui::UiForest>()
            .and_then(|forest| forest.find(&"debug_perf_stage_row_0".into()))
            .expect("stage row");
        let fps = world
            .get_resource::<ignit_ui::UiForest>()
            .and_then(|forest| forest.find(&"debug_perf_fps".into()))
            .expect("fps row");
        {
            let mut events = world
                .get_resource_mut::<ignit_ecs::Events<UiEvent>>()
                .expect("ui events");
            events.send(UiEvent::Action {
                entity: stage,
                id: "debug_perf_stage_row_0".into(),
                action: UiAction::new("debug_perf_series_0"),
            });
            events.send(UiEvent::Action {
                entity: fps,
                id: "debug_perf_fps".into(),
                action: UiAction::new("debug_perf_series_fps"),
            });
        }

        handle_events(&mut world, panel);

        {
            let state = world.get_resource::<DebugUiState>().expect("state");
            assert!(state.graph_series.contains(&GraphSeries::Stage(0)));
            assert!(state.graph_series.contains(&GraphSeries::Fps));
        }

        let metric = world
            .get_resource::<ignit_ui::UiForest>()
            .and_then(|forest| forest.find(&"debug_perf_metric".into()))
            .expect("metric dropdown");
        {
            let store = world
                .get_component_store_mut::<UiWidget>()
                .expect("widgets");
            let widget = store
                .get_mut_store()
                .get_component_mut(metric.index)
                .expect("metric widget");
            let UiWidgetSpec::Dropdown { selected, .. } = &mut widget.spec else {
                panic!("metric selector is a dropdown");
            };
            *selected = METRICS
                .iter()
                .position(|metric| *metric == GraphMetric::All)
                .expect("All metric");
        }

        refresh_performance(&mut world, true);

        assert_eq!(
            world
                .get_resource::<DebugUiState>()
                .expect("state")
                .graph_metric,
            GraphMetric::All
        );
    }

    #[test]
    fn physics_series_pin_a_graph_from_history() {
        let mut world = World::new();
        let mut state = DebugUiState::new(KeyCode::F1);
        state.graph_series.insert(GraphSeries::Physics2D(0));
        world.insert_resource(state);
        let _ = build_document(&mut world).expect("document");

        let mut history = PhysicsTimingHistory::default();
        let mut snapshot = PhysicsDiagnostics {
            frame_ms: 1.0,
            ..Default::default()
        };
        history.record(&snapshot, 0.0, Some(10.0));
        snapshot.frame_ms = 2.0;
        history.record(&snapshot, 1.0, Some(10.0));

        let mut diagnostics = PhysicsDiagnostics2D::from(snapshot);
        diagnostics.history = history;
        world.insert_resource(diagnostics);

        refresh_performance(&mut world, true);

        let title = world
            .get_resource::<ignit_ui::UiForest>()
            .and_then(|forest| forest.find(&"debug_perf_graph_title_0".into()))
            .and_then(|entity| {
                world
                    .get_component_store::<UiText>()
                    .and_then(|store| store.get_component(entity.index).cloned())
            })
            .expect("graph title");
        assert!(
            title.value.contains("Physics 2D · frame"),
            "{}",
            title.value
        );

        let name = world
            .get_resource::<ignit_ui::UiForest>()
            .and_then(|forest| forest.find(&"debug_perf_physics_2d_name_0".into()))
            .and_then(|entity| {
                world
                    .get_component_store::<UiText>()
                    .and_then(|store| store.get_component(entity.index).cloned())
            })
            .expect("physics row name");
        assert!(name.value.starts_with('●'), "{}", name.value);

        let slot_visible = world
            .get_resource::<ignit_ui::UiForest>()
            .and_then(|forest| forest.find(&"debug_perf_graph_slot_0".into()))
            .and_then(|entity| {
                world
                    .get_component_store::<UiStyle>()
                    .and_then(|store| store.get_component(entity.index).cloned())
            })
            .and_then(|style| style.visible);
        assert_eq!(slot_visible, Some(true));
    }

    #[test]
    fn five_selected_series_get_their_own_numbered_slots() {
        let mut world = World::new();
        world.insert_resource(DebugUiState::new(KeyCode::F1));
        let _ = build_document(&mut world).expect("document");
        world.insert_resource(FrameTimings::new());
        for index in 0..5 {
            crate::handle_debug_message_world(
                DebugMessage::ToggleGraphSeries(GraphSeries::Stage(index)),
                &mut world,
            );
        }

        refresh_performance(&mut world, true);

        for slot in 0..5 {
            let slot_entity = world
                .get_resource::<ignit_ui::UiForest>()
                .and_then(|forest| forest.find(&format!("debug_perf_graph_slot_{slot}").into()))
                .expect("graph slot");
            let style = world
                .get_component_store::<ignit_ui::UiStyle>()
                .and_then(|store| store.get_component(slot_entity.index).cloned())
                .expect("slot style");
            assert_eq!(style.visible, Some(true), "slot {slot} is visible");
            let title = world
                .get_resource::<ignit_ui::UiForest>()
                .and_then(|forest| forest.find(&format!("debug_perf_graph_title_{slot}").into()))
                .and_then(|entity| {
                    world
                        .get_component_store::<UiText>()
                        .and_then(|store| store.get_component(entity.index).cloned())
                })
                .expect("slot title");
            assert!(
                title.value.starts_with(&format!("{} · ", slot + 1)),
                "{}",
                title.value
            );
            assert!(title.value.contains('('), "{}", title.value);
        }

        let hidden = world
            .get_resource::<ignit_ui::UiForest>()
            .and_then(|forest| forest.find(&"debug_perf_graph_slot_5".into()))
            .and_then(|entity| {
                world
                    .get_component_store::<ignit_ui::UiStyle>()
                    .and_then(|store| store.get_component(entity.index).cloned())
            })
            .expect("sixth slot style");
        assert_eq!(hidden.visible, Some(false));

        let state = world.get_resource::<DebugUiState>().expect("state");
        assert_eq!(state.graph_series.len(), 5);
        assert!(!state.graph_series.contains(&GraphSeries::Cdt));
    }

    #[test]
    fn chart_dropdown_applies_a_locally_selected_graph_style() {
        let mut world = World::new();
        world.insert_resource(DebugUiState::new(KeyCode::F1));
        let _ = build_document(&mut world).expect("document");
        world.insert_resource(FrameTimings::new());
        crate::handle_debug_message_world(
            DebugMessage::ToggleGraphSeries(GraphSeries::Fps),
            &mut world,
        );

        let chart = world
            .get_resource::<ignit_ui::UiForest>()
            .and_then(|forest| forest.find(&"debug_perf_chart".into()))
            .expect("chart dropdown");
        {
            let store = world
                .get_component_store_mut::<UiWidget>()
                .expect("widgets");
            let widget = store
                .get_mut_store()
                .get_component_mut(chart.index)
                .expect("chart widget");
            let UiWidgetSpec::Dropdown { selected, .. } = &mut widget.spec else {
                panic!("chart selector is a dropdown");
            };
            *selected = 1;
        }

        refresh_performance(&mut world, true);

        let graph = world
            .get_resource::<ignit_ui::UiForest>()
            .and_then(|forest| forest.find(&"debug_perf_graph_0".into()))
            .expect("graph widget");
        let spec = world
            .get_component_store::<UiWidget>()
            .and_then(|store| store.get_component(graph.index).cloned())
            .expect("graph spec");
        let UiWidgetSpec::Graph { style, .. } = spec.spec else {
            panic!("graph slot is a graph");
        };
        assert_eq!(style, UiGraphStyle::Line);
        assert_eq!(
            world
                .get_resource::<DebugUiState>()
                .expect("state")
                .graph_style,
            UiGraphStyle::Line
        );
    }

    #[test]
    fn clicking_a_stage_row_toggles_that_rows_series() {
        let mut world = World::new();
        world.insert_resource(DebugUiState::new(KeyCode::F1));
        let (root, panel) = build_document(&mut world).expect("document");
        if let Some(entity) = find(&world, pipeline::WINDOW_ID) {
            set_panel_open(&mut world, entity, false);
        }
        set_visible(&mut world, root, true);
        let mut text = ignit_ui::UiFallbackTextMeasure;
        ignit_ui::update(&mut world, &mut text);

        let index = 0;
        let row = world
            .get_resource::<ignit_ui::UiForest>()
            .and_then(|forest| forest.find(&format!("debug_perf_stage_row_{index}").into()))
            .expect("stage row");
        let rect = world
            .get_component_store::<ignit_ui::UiComputed>()
            .and_then(|store| store.get_component(row.index).copied())
            .expect("row rect");
        let pointer = ignit_ui::UiPoint::new(
            rect.rect.x + rect.rect.width * 0.8,
            rect.rect.y + rect.rect.height * 0.5,
        );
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
        handle_events(&mut world, panel);

        let state = world.get_resource::<DebugUiState>().expect("state");
        assert!(state.graph_series.contains(&GraphSeries::Stage(index)));
        assert!(
            !state.graph_series.contains(&GraphSeries::Stage(
                ignit_ecs_bridge::TIMING_STAGES.len() - 1
            )),
            "the bottom row must not be toggled"
        );
    }

    #[test]
    fn graph_plot_samples_the_selected_window_instead_of_truncating_it() {
        let mut timings = FrameTimings::new();
        let config = TimingsHistoryConfig {
            enabled: true,
            window_secs: 150.0,
        };
        let mut durations = vec![0.0; ignit_ecs_bridge::TIMING_STAGES.len()];
        for index in 0..300 {
            durations[0] = index as f64;
            timings.record_at(&durations, index as f64 * 0.5, 16.0, config);
        }

        let wide = graph_plot(
            &timings,
            GraphSeries::Stage(0),
            GraphMetric::Last,
            150.0,
            UiGraphStyle::Bars,
        );
        assert_eq!(wide.series[0].values.len(), MAX_GRAPH_SAMPLES);
        assert!(
            (wide.series[0].values[0] - 2.0).abs() < 1.0e-4,
            "the first bucket keeps its raw peak"
        );

        let narrow = graph_plot(
            &timings,
            GraphSeries::Stage(0),
            GraphMetric::Last,
            10.0,
            UiGraphStyle::Bars,
        );
        assert!(
            narrow.series[0].values.len() < MAX_GRAPH_SAMPLES,
            "a short window keeps its own sample count"
        );
        assert!(
            (narrow.series[0].values[0] - 279.0).abs() < 1.0e-4,
            "the short window starts at the window cutoff"
        );
        assert!(wide.axis.contains("last 150 s"), "{}", wide.axis);
        assert!(narrow.axis.contains("last 10 s"), "{}", narrow.axis);
        assert_eq!(wide.y_labels.len(), 3);
        assert_eq!(wide.y_labels[0], "0 ms");
    }

    #[test]
    fn time_ticks_choose_a_readable_step() {
        assert_eq!(time_tick_labels(10.0), vec!["-10s", "-5s", "now"]);
        assert_eq!(time_tick_labels(30.0), vec!["-30s", "-20s", "-10s", "now"]);
        assert_eq!(
            time_tick_labels(60.0),
            vec!["-60s", "-45s", "-30s", "-15s", "now"]
        );
    }

    #[test]
    fn last_and_all_keep_a_spike_at_the_same_position() {
        let mut timings = FrameTimings::new();
        let config = TimingsHistoryConfig {
            enabled: true,
            window_secs: 150.0,
        };
        let mut durations = vec![0.0; ignit_ecs_bridge::TIMING_STAGES.len()];
        for index in 0..300 {
            durations[0] = if index == 150 { 100.0 } else { 1.0 };
            timings.record_at(&durations, index as f64 * 0.5, 16.0, config);
        }

        let last = graph_plot(
            &timings,
            GraphSeries::Stage(0),
            GraphMetric::Last,
            150.0,
            UiGraphStyle::Bars,
        );
        let all = graph_plot(
            &timings,
            GraphSeries::Stage(0),
            GraphMetric::All,
            150.0,
            UiGraphStyle::Bars,
        );
        let last_index = last.series[0]
            .values
            .iter()
            .position(|value| *value >= 100.0)
            .expect("Last spike");
        let all_index = all.series[0]
            .values
            .iter()
            .position(|value| *value >= 100.0)
            .expect("All spike");
        assert_eq!(last_index, all_index);
        assert!(last_index > 0 && last_index < last.series[0].values.len() - 1);
    }

    #[test]
    fn graph_axis_max_and_health_colours_are_stable() {
        assert_eq!(graph_axis_max(0.2), 1.0);
        assert_eq!(graph_axis_max(15.0), 20.0);
        assert_eq!(graph_axis_max(120.0), 150.0);

        let mut samples = vec![10.0; 120];
        samples[37] = 1_000.0;
        assert!(
            graph_axis_max(robust_peak(samples)) <= 12.0,
            "one transient spike must not blow up the axis"
        );

        assert_eq!(graph_health_color(GraphSeries::Fps, 60.0), GOOD_COLOR);
        assert_eq!(graph_health_color(GraphSeries::Fps, 45.0), WARN_COLOR);
        assert_eq!(graph_health_color(GraphSeries::Fps, 20.0), BAD_COLOR);
        assert_eq!(graph_health_color(GraphSeries::Cdt, 16.0), GOOD_COLOR);
        assert_eq!(graph_health_color(GraphSeries::Cdt, 25.0), WARN_COLOR);
        assert_eq!(graph_health_color(GraphSeries::Cdt, 40.0), BAD_COLOR);
    }

    #[test]
    fn table_statistics_age_out_of_the_selected_window() {
        let mut timings = FrameTimings::new();
        let config = TimingsHistoryConfig {
            enabled: true,
            window_secs: 150.0,
        };
        let mut durations = vec![0.0; ignit_ecs_bridge::TIMING_STAGES.len()];
        for (index, value) in [(0, 100.0), (5, 2.0), (15, 4.0)] {
            durations[0] = value;
            timings.record_at(&durations, index as f64, 16.0, config);
        }

        let rows = timing_rows_from_frame(&timings, &BTreeSet::new(), 10.0);
        let values = rows[0]
            .1
            .split_whitespace()
            .map(|value| value.parse::<f64>().expect("number"))
            .collect::<Vec<_>>();
        assert_eq!(values, vec![4.0, 3.0, 4.0]);
        assert!(
            !rows[0].1.contains("100"),
            "the expired start-up spike must not pin the table: {}",
            rows[0].1
        );
    }

    #[test]
    fn graph_plot_builds_the_all_band_from_rolling_stats() {
        let mut timings = FrameTimings::new();
        let config = TimingsHistoryConfig {
            enabled: true,
            window_secs: 10.0,
        };
        let mut durations = vec![0.0; ignit_ecs_bridge::TIMING_STAGES.len()];
        for (index, value) in [1.0, 3.0, 2.0, 4.0].into_iter().enumerate() {
            durations[0] = value;
            timings.record_at(&durations, index as f64 * 0.5, 16.0, config);
        }

        let plot = graph_plot(
            &timings,
            GraphSeries::Stage(0),
            GraphMetric::All,
            10.0,
            UiGraphStyle::Bars,
        );

        assert_eq!(plot.series.len(), 4, "last, avg, min, max");
        assert_eq!(plot.series[0].values, vec![1.0, 3.0, 2.0, 4.0]);
        assert_eq!(plot.series[1].values, vec![1.0, 2.0, 2.0, 3.0]);
        assert_eq!(plot.series[2].values, vec![1.0, 1.0, 1.0, 2.0]);
        assert_eq!(plot.series[3].values, vec![1.0, 3.0, 3.0, 4.0]);
        assert!(
            plot.series[0].colors.is_empty(),
            "Last keeps its own colour in All mode"
        );
        assert_eq!(
            plot.series[1].colors.len(),
            4,
            "only Avg uses health colours"
        );
        assert_ne!(plot.series[0].color, plot.series[2].color);
        assert_ne!(plot.series[2].color, plot.series[3].color);
        assert_ne!(plot.series[1].color, plot.series[3].color);
        assert!((plot.max - 5.0).abs() < 1.0e-4, "rounded axis maximum");
        assert!(plot.title.ends_with("(All)"), "{}", plot.title);
        assert!(plot.axis.contains("ms"), "{}", plot.axis);
    }

    #[test]
    fn refresh_updates_fps_and_toggles() {
        let mut world = World::new();
        let _ = build_document(&mut world).expect("document");
        world.insert_resource(FpsStats {
            fps: 120,
            total_delta_time: 1.0,
            cycle_delta_time: 0.008,
        });
        world.insert_resource(PerformanceLogConfig {
            console: true,
            csv: false,
        });
        refresh_performance(&mut world, true);

        let text = world
            .get_resource::<ignit_ui::UiForest>()
            .and_then(|forest| forest.find(&"debug_perf_fps".into()))
            .and_then(|entity| {
                world
                    .get_component_store::<UiText>()
                    .and_then(|store| store.get_component(entity.index).cloned())
            })
            .unwrap();
        assert!(text.value.contains("120.0"), "{}", text.value);
        assert!(text.value.contains("8.00 ms"), "{}", text.value);

        let toggle = world
            .get_resource::<ignit_ui::UiForest>()
            .and_then(|forest| forest.find(&"debug_perf_console".into()))
            .and_then(|entity| {
                world
                    .get_component_store::<UiWidget>()
                    .and_then(|store| store.get_component(entity.index).cloned())
            })
            .unwrap();
        assert!(matches!(toggle.spec, UiWidgetSpec::Toggle { on: true }));
    }

    #[test]
    fn all_metrics_graph_shows_a_colour_legend() {
        let mut world = World::new();
        world.insert_resource(DebugUiState::new(KeyCode::F1));
        let _ = build_document(&mut world).expect("document");
        world.insert_resource(FrameTimings::new());
        crate::handle_debug_message_world(
            DebugMessage::ToggleGraphSeries(GraphSeries::Fps),
            &mut world,
        );
        crate::handle_debug_message_world(
            DebugMessage::SetGraphMetric(GraphMetric::All),
            &mut world,
        );

        refresh_performance(&mut world, true);

        let legend = world
            .get_resource::<ignit_ui::UiForest>()
            .and_then(|forest| forest.find(&"debug_perf_graph_legend_0".into()))
            .expect("legend row");
        let style = world
            .get_component_store::<UiStyle>()
            .and_then(|store| store.get_component(legend.index).cloned())
            .expect("legend style");
        assert_eq!(style.visible, Some(true));

        for (index, (label, color)) in ALL_LEGEND.into_iter().enumerate() {
            let label_entity = world
                .get_resource::<ignit_ui::UiForest>()
                .and_then(|forest| {
                    forest.find(&format!("debug_perf_graph_legend_0_label_{index}").into())
                })
                .expect("legend label");
            let text = world
                .get_component_store::<UiText>()
                .and_then(|store| store.get_component(label_entity.index).cloned())
                .expect("legend text");
            assert_eq!(text.value, label);

            let swatch = world
                .get_resource::<ignit_ui::UiForest>()
                .and_then(|forest| {
                    forest.find(&format!("debug_perf_graph_legend_0_swatch_{index}").into())
                })
                .expect("legend swatch");
            let style = world
                .get_component_store::<UiStyle>()
                .and_then(|store| store.get_component(swatch.index).cloned())
                .expect("swatch style");
            assert_eq!(style.background, Some(ignit_ui::UiColor::Rgba(color)));
        }

        crate::handle_debug_message_world(
            DebugMessage::SetGraphMetric(GraphMetric::Last),
            &mut world,
        );
        refresh_performance(&mut world, true);
        let style = world
            .get_component_store::<UiStyle>()
            .and_then(|store| store.get_component(legend.index).cloned())
            .expect("legend style");
        assert_eq!(style.visible, Some(false));
    }

    #[test]
    fn closing_the_debug_ui_restores_game_debug_settings() {
        let mut world = World::new();
        let mut settings = DebugRenderSettings::default();
        settings.enabled = true;
        settings.wireframe = true;
        world.insert_resource(DebugToggleState {
            key: None,
            modifiers: Default::default(),
            was_pressed: false,
            settings,
        });
        let mut last_visible = Some(false);
        let mut saved = None;

        assert!(sync_debug_render_visibility(
            &mut world,
            true,
            &mut last_visible,
            &mut saved,
        ));
        {
            let mut toggle = world.get_resource_mut::<DebugToggleState>().unwrap();
            toggle.settings.wireframe = false;
            toggle.settings.grid_axes = true;
            toggle.settings.enabled = false;
        }
        assert!(sync_debug_render_visibility(
            &mut world,
            false,
            &mut last_visible,
            &mut saved,
        ));

        let restored = world.get_resource::<DebugToggleState>().unwrap().settings;
        assert!(restored.enabled);
        assert!(restored.wireframe);
        assert!(!restored.grid_axes);
        assert!(saved.is_none());
        assert!(!sync_debug_render_visibility(
            &mut world,
            false,
            &mut last_visible,
            &mut saved,
        ));
    }

    #[test]
    fn mobile_toggle_root_is_built_hidden() {
        let mut world = World::new();
        let _ = build_document(&mut world).expect("document");
        let forest = world.get_resource::<ignit_ui::UiForest>().unwrap();
        let root = forest.find(&MOBILE_ROOT_ID.into()).expect("mobile root");
        let button = forest
            .find(&MOBILE_BUTTON_ID.into())
            .expect("mobile toggle button");
        let style = world
            .get_component_store::<UiStyle>()
            .and_then(|store| store.get_component(root.index).cloned())
            .unwrap();
        assert_eq!(style.visible, Some(false));
        let action = world
            .get_component_store::<ignit_ui::UiAction>()
            .and_then(|store| store.get_component(button.index).cloned())
            .unwrap();
        assert_eq!(action.name, MOBILE_TOGGLE_ACTION);
    }

    #[test]
    fn mobile_toggle_action_shows_the_overlay() {
        let mut world = World::new();
        world.insert_resource(DebugUiState::new(KeyCode::F1));
        let (root, panel) = build_document(&mut world).expect("document");
        let mobile = world
            .get_resource::<ignit_ui::UiForest>()
            .unwrap()
            .find(&MOBILE_ROOT_ID.into())
            .expect("mobile root");
        world
            .get_resource_mut::<ignit_ecs::Events<UiEvent>>()
            .unwrap()
            .send(UiEvent::Action {
                entity: mobile,
                id: ignit_ui::UiId::from(MOBILE_BUTTON_ID),
                action: UiAction::new(MOBILE_TOGGLE_ACTION),
            });

        let mut system = DebugUiSystem {
            state: DebugUiRoot {
                root,
                panel,
                mobile,
            },
            last_refresh: Instant::now() - REFRESH,
            last_graph_refresh: Instant::now() - GRAPH_REFRESH,
            last_visible: Some(false),
            saved_debug_settings: None,
        };
        system.run(&mut world);

        assert!(world.get_resource::<DebugUiState>().unwrap().next_visible);
        let style = world
            .get_component_store::<UiStyle>()
            .and_then(|store| store.get_component(root.index).cloned())
            .unwrap();
        assert_eq!(style.visible, Some(true));
    }
}
