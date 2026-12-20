//! Shared UI state and message type for the debug panels.

use std::any::TypeId;
use std::collections::{BTreeSet, HashSet};

use ignit_app::OrthographicForwardMode;
use ignit_camera::ProjectionMode;
use ignit_debug_render::BoundsMode;
use ignit_ecs::Entity;
use ignit_ecs_bridge::{
    CloudMode, CloudQuality, ShadowPcf, SkinningMode, TIMING_STAGES, VolumetricQuality,
};
use ignit_physics::PhysicsTimingMetric;
use ignit_renderer::{AntiAliasing, DebugChannel, DebugView, SmaaQuality};
use ignit_ui::UiGraphStyle;

/// A message published by one of the debug panels.
///
/// Panels are ECS-native widgets built from the debug document, so this
/// enum is private to this crate and does
/// not constrain the application's own panel messages.
#[derive(Debug, Clone, PartialEq)]
pub enum DebugMessage {
    /// Focus a different bottom-panel tab.
    SetTab(usize),
    /// Select an entity in the ECS tree, or clear the selection with `None`.
    SelectEntity(Option<Entity>),
    /// Expand or collapse the component list of an entity.
    ToggleEntity(Entity),
    /// Show only entities whose index, label or component names match.
    SetFilter(String),
    /// Add or remove a series from the performance graph list.
    ToggleGraphSeries(GraphSeries),
    /// Choose which statistic the performance graphs plot.
    SetGraphMetric(GraphMetric),
    /// Choose how the performance graphs are painted.
    SetGraphStyle(UiGraphStyle),
    /// Set the graph history window from the slider.
    SetGraphWindow(f32),
    /// Update the exact graph window text without applying it yet.
    EditGraphWindow(String),
    /// Apply the graph window text field.
    ApplyGraphWindow,
    /// Show only log records at or above this level.
    SetMinLevel(log::LevelFilter),
    /// Drop the captured log buffer.
    ClearLog,
    /// The text of an editable field changed but has not been applied yet.
    EditField(crate::panels::edit::FieldKey, String),
    /// Apply the field's buffered text.
    ///
    /// The text is not carried in the message: pressing Enter in a `text_input`
    /// and pressing the `set` button both mean "apply what is in the buffer",
    /// and `text_input::on_submit` takes a fixed message rather than a closure,
    /// so one message serves both.
    ApplyField(crate::panels::edit::FieldKey),
    /// Apply a numeric field from a slider.
    SetNumericField(crate::panels::edit::FieldKey, f32),
    /// Add an instance to the selected entity's `ModelInstances`.
    AddModelInstance(Entity),
    /// Remove the selected entity from the world.
    DespawnEntity(Entity),
    /// Remove one model instance by its ULID's integer representation.
    RemoveModelInstance {
        /// Entity whose model instances are edited.
        entity: Entity,
        /// Integer representation of the instance ULID to remove.
        ulid: u128,
    },
    /// Select the entity the animation panel controls.
    SelectAnimationEntity(Option<Entity>),
    /// Select the entity the audio panel controls.
    SelectAudioEntity(Option<Entity>),
    /// Pause or resume one entity's animation.
    SetAnimationPlaying {
        /// Entity whose animation is controlled.
        entity: Entity,
        /// Whether the animation should play.
        playing: bool,
    },
    /// Enable or disable looping for one entity's animation.
    SetAnimationLooping {
        /// Entity whose animation is controlled.
        entity: Entity,
        /// Whether playback loops at the end of the clip.
        looping: bool,
    },
    /// Set the playback speed of one entity's animation.
    SetAnimationSpeed {
        /// Entity whose animation is controlled.
        entity: Entity,
        /// Playback speed multiplier.
        speed: f32,
    },
    /// Seek one entity's animation to a time in seconds.
    SetAnimationTime {
        /// Entity whose animation is controlled.
        entity: Entity,
        /// New playback time in seconds.
        time: f32,
    },
    /// Crossfade one entity to an imported clip by name.
    PlayAnimationClip {
        /// Entity whose animation is controlled.
        entity: Entity,
        /// Name of the imported clip to crossfade to.
        clip: String,
    },
    /// Flip a panel's visibility.
    TogglePanel(PanelId),
    /// Close one panel's window.
    HidePanel(PanelId),
    /// Flip a panel's visibility in the debug overlay.
    ToggleNextPanel(PanelId),
    /// Close one panel's window in the debug overlay.
    HideNextPanel(PanelId),
    /// Show the overlay and restore every panel. Used by the mobile touch
    /// toggle, where no keyboard is available to press the toggle key.
    ShowDebugUi,
    /// Hide the whole overlay. Used by the tabbed layout, which has no title
    /// bars to close.
    HideDebugUi,
    /// Hide only the debug overlay.
    HideDebugUiNext,
    /// Select the 3D scene anti-aliasing mode.
    SetAntiAliasing(AntiAliasing),
    /// Display a raw render-stage buffer.
    SetDebugView(DebugView),
    /// Enable or disable one colour channel in the debug views.
    SetDebugChannel {
        /// Colour channel to change.
        channel: DebugChannel,
        /// Whether the channel is shown.
        enabled: bool,
    },
    /// Exposure curve applied to HDR debug views.
    SetDebugExposure(f32),
    /// Bloom mip shown by the bloom debug view.
    SetDebugBloomMip(u32),
    /// Volumetric froxel slice shown by the volumetric debug view.
    SetDebugVolumeSlice(u32),
    /// Point-light cube face shown by the point-shadow debug view.
    SetDebugPointFace(u32),
    /// View the scene from a light, or restore the previous camera with `None`.
    SetLightCamera(Option<Entity>),
    /// Select the SMAA quality preset.
    SetSmaaQuality(SmaaQuality),
    /// Set the internal 3D render scale and switch to fixed scaling.
    SetRenderScale(f32),
    /// Select a fixed render-scale preset, in percent.
    SetRenderScalePercent(u32),
    /// Enable or disable adaptive render scaling.
    SetAdaptiveRenderScale(bool),
    /// Set the frame-rate target used by adaptive render scaling.
    SetPerformanceTargetFps(u32),
    /// Enable or disable the runtime frame cap.
    SetFrameCapEnabled(bool),
    /// Set the frame rate for the runtime frame cap.
    SetFrameCapFps(u32),
    /// Enable or disable VSync presentation.
    SetVsync(bool),
    /// Set the exposure used by the tonemap.
    SetExposure(f32),
    /// Enable or disable HDR bloom/glare.
    SetBloomEnabled(bool),
    /// Enable or disable deferred lighting for opaque models.
    SetDeferredEnabled(bool),
    /// Enable or disable screen-space reflections.
    SetReflectionsEnabled(bool),
    /// Set the screen-space reflection intensity.
    SetReflectionIntensity(f32),
    /// Enable or disable the sub-LSB output dither in the tonemap.
    SetDither(bool),
    /// Enable or disable periodic FPS/timing/cache logging.
    SetPerformanceLogging(bool),
    /// Enable or disable CSV performance capture.
    SetPerformanceCsv(bool),
    /// Enable or disable the debug-render overlay.
    SetDebugOverlay(bool),
    /// Select which model bounds the debug overlay draws.
    SetDebugBounds(BoundsMode),
    /// Toggle camera/frozen frustum rendering.
    SetDebugFrustum(bool),
    /// Toggle light indicator rendering.
    SetDebugLights(bool),
    /// Toggle model wireframe rendering.
    SetDebugWireframe(bool),
    /// Toggle world grid/axes rendering.
    SetDebugGridAxes(bool),
    /// Toggle shadow-map frustum rendering.
    SetDebugShadowFrusta(bool),
    /// Toggle the selected-entity highlight.
    SetDebugSelection(bool),
    /// Toggle skeleton bone rendering.
    SetDebugBones(bool),
    /// Toggle skin-weight visualization.
    SetDebugWeights(bool),
    /// Select which shadow-map layer the debug view shows.
    SetDebugShadowLayer(u32),
    /// Select the shadow comparison-tap quality.
    SetShadowPcf(ShadowPcf),
    /// Set the dynamic sky's time of day, in hours since midnight.
    SetSkyHours(f32),
    /// Set the dynamic sky's sun azimuth, in radians.
    SetSkyAzimuth(f32),
    /// Set how many hours the sky clock advances per real second.
    SetSkySpeed(f32),
    /// Pause or resume the dynamic sky clock.
    SetSkyPaused(bool),
    /// Switch one animation's model between deformation paths.
    SetAnimationSkinning {
        /// Entity whose skinned model is controlled.
        entity: Entity,
        /// Deformation mode to select.
        mode: SkinningMode,
    },
    /// Select the joint whose skin weights are visualized.
    SetAnimationWeightJoint {
        /// Entity whose skeleton owns the joint.
        entity: Entity,
        /// Name of the joint to visualize.
        joint: String,
    },
    /// Set the HDR brightness where bloom starts.
    SetBloomThreshold(f32),
    /// Set the bloom contribution strength.
    SetBloomIntensity(f32),
    /// Set the post-tonemap contrast multiplier.
    SetContrast(f32),
    /// Enable or disable positional-light screen-space glare.
    SetLightGlare(bool),
    /// Enable or disable the star flare inside positional glare.
    SetGlareStars(bool),
    /// Set the number of star arms (4, 6, or 8).
    SetGlareArms(u32),
    /// Set the star intensity near the light core.
    SetGlareStarInner(f32),
    /// Set the star intensity toward the arm tips.
    SetGlareStarOuter(f32),
    /// Set the star arm length as a multiple of the glare radius.
    SetGlareStarLength(f32),
    /// Switch the active camera between perspective and orthographic.
    SetProjection(ProjectionMode),
    /// Choose how W/S behaves for an orthographic camera.
    SetOrthoForwardMode(OrthographicForwardMode),
    /// Enable or disable volumetric lighting and height fog.
    SetVolumetricsEnabled(bool),
    /// Set the uniform fog density.
    SetVolumetricDensity(f32),
    /// Set the world-space Y height where the height-fog layer starts.
    SetVolumetricHeightBase(f32),
    /// Set the additional height-fog density.
    SetVolumetricHeightDensity(f32),
    /// Set how quickly height fog falls off with altitude.
    SetVolumetricHeightFalloff(f32),
    /// Set the volumetric scattering coefficient.
    SetVolumetricScattering(f32),
    /// Set the volumetric extinction coefficient.
    SetVolumetricExtinction(f32),
    /// Set the diffuse sky/IBL contribution to fog.
    SetVolumetricEnvironmentIntensity(f32),
    /// Set the Henyey-Greenstein anisotropy.
    SetVolumetricAnisotropy(f32),
    /// Stop integrating fog after this distance.
    SetVolumetricMaxDistance(f32),
    /// Enable or disable volumetric temporal history.
    SetVolumetricTemporalHistory(bool),
    /// Select the froxel grid quality tier.
    SetVolumetricQuality(VolumetricQuality),
    /// Select the analytic cloud deck mode.
    SetCloudMode(CloudMode),
    /// Set the cloud deck coverage.
    SetCloudCoverage(f32),
    /// Set the cloud edge softness.
    SetCloudSoftness(f32),
    /// Set the cloud deck peak density.
    SetCloudDensity(f32),
    /// Set the cloud noise cell size in metres.
    SetCloudCellSize(f32),
    /// Set the cloud deck altitude in metres.
    SetCloudAltitude(f32),
    /// Set the raymarched cloud slab thickness in metres.
    SetCloudThickness(f32),
    /// Set the high-frequency detail amplitude.
    SetCloudDetail(f32),
    /// Set the direct sun strength on the deck.
    SetCloudSunStrength(f32),
    /// Set the raymarch step quality tier.
    SetCloudQuality(CloudQuality),
    /// Enable or disable temporal reprojection for raymarched clouds.
    SetCloudTemporalHistory(bool),
    /// Set the raymarched cloud shadow strength on scene geometry.
    SetCloudShadowStrength(f32),
    /// Set the deck drift speed in noise cells per second.
    SetCloudWindSpeed(f32),
    /// Set the deck drift direction in radians.
    SetCloudWindDirection(f32),
}

/// The shortest selectable graph history window, in seconds.
pub const MIN_GRAPH_WINDOW_SECS: f32 = 0.5;
/// The longest selectable graph history window, in seconds.
pub const MAX_GRAPH_WINDOW_SECS: f32 = 60.0;
/// The default graph history window, in seconds.
pub const DEFAULT_GRAPH_WINDOW_SECS: f32 = 10.0;

/// Formats seconds for the slider label / numeric input.
pub fn format_seconds(value: f32) -> String {
    let mut text = format!("{value:.2}");

    while text.ends_with('0') {
        text.pop();
    }
    if text.ends_with('.') {
        text.pop();
    }

    text
}

/// A series that can be plotted in the performance panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum GraphSeries {
    /// One of the per-stage timings.
    Stage(usize),
    /// One of the 2D physics timing metrics.
    Physics2D(usize),
    /// One of the 3D physics timing metrics.
    Physics3D(usize),
    /// Instantaneous frames per second, derived from frame time.
    Fps,
    /// Wall-clock frame delta in milliseconds.
    Cdt,
}

/// Which statistic of a timing stage the performance graphs plot.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum GraphMetric {
    /// The most recent frame's duration.
    #[default]
    Last,
    /// The mean over a short rolling window.
    Avg,
    /// The smallest value in a short rolling window.
    Min,
    /// The largest value in a short rolling window.
    Max,
    /// Last, rolling average and the rolling min/max band together.
    All,
}

/// Identifies one of the debug panels, for show/hide and focus.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PanelId {
    /// Frame timings, graphs, and the per-frame performance table.
    Performance,
    /// Entity tree, component inspector, and component field editing.
    Ecs,
    /// Captured log console with level filtering.
    Console,
    /// Anti-aliasing, post-processing, sky, cloud, volumetric, and debug-render
    /// controls.
    Rendering,
    /// Animation selection, playback, clip crossfading, and skin debugging.
    Animation,
    /// Live atlas of every render stage with GPU timings and debug views.
    Pipeline,
    /// Audio sources, mixer buses, zones, and backend diagnostics.
    Audio,
}

impl PanelId {
    /// The panel's index in [`DebugUiState::panels`].
    pub const fn index(self) -> usize {
        match self {
            Self::Performance => 0,
            Self::Ecs => 1,
            Self::Console => 2,
            Self::Rendering => 3,
            Self::Animation => 4,
            Self::Pipeline => 5,
            Self::Audio => 6,
        }
    }

    /// The panel for a [`panels`](DebugUiState::panels) index.
    pub const fn from_index(index: usize) -> Option<Self> {
        match index {
            0 => Some(Self::Performance),
            1 => Some(Self::Ecs),
            2 => Some(Self::Console),
            3 => Some(Self::Rendering),
            4 => Some(Self::Animation),
            5 => Some(Self::Pipeline),
            6 => Some(Self::Audio),
            _ => None,
        }
    }

    /// The panel's name, used by the tab strip and the window title bar.
    pub const fn title(self) -> &'static str {
        match self {
            Self::Performance => "Performance",
            Self::Ecs => "ECS",
            Self::Console => "Console",
            Self::Rendering => "Rendering",
            Self::Animation => "Animation",
            Self::Pipeline => "Pipeline",
            Self::Audio => "Audio",
        }
    }
}

/// Number of registered debug panels.
pub const PANEL_COUNT: usize = 7;

/// How many characters of a component's `Debug` output to show before
/// truncating.
///
/// A single component can hold a megabyte of data, and the tree is rebuilt
/// every frame, so unbounded formatting would stall the render loop.
pub const VALUE_PREVIEW_CHARS: usize = 200;

/// At most this many rows are built per frame across all panels.
///
/// The ECS world can hold hundreds of thousands of entities; materialising a
/// row for each would make the panel unusable long before the list was even
/// scrolled.
pub const MAX_ROWS: usize = 200;

/// All debug-UI state, held as an ECS resource.
///
/// The UI refreshes panels at a fixed cadence, so this is
/// where a panel's own state has to live — there is no persistent program.
#[derive(Debug, Clone)]
pub struct DebugUiState {
    /// Whether any debug panel is being shown at all.
    pub visible: bool,
    /// Per-panel visibility, for panels the user has dismissed.
    pub panels: [bool; PANEL_COUNT],
    /// Which bottom-panel tab is showing.
    pub active_tab: usize,
    /// The entity whose components are listed in the ECS panel.
    pub selected: Option<Entity>,
    /// The entity whose animation the Animation panel controls.
    pub animation_entity: Option<Entity>,
    /// The entity whose audio source the Audio panel controls.
    pub audio_entity: Option<Entity>,
    /// Entities whose component list is expanded.
    pub expanded: HashSet<Entity>,
    /// Read-only component previews the user expanded to their full text.
    pub expanded_details: HashSet<(Entity, TypeId)>,
    /// Entity-tree filter; matches the entity index, label or component type
    /// name.
    pub filter: String,
    /// The series whose graphs are shown. Empty means no graph is pinned.
    pub graph_series: BTreeSet<GraphSeries>,
    /// Which statistic those graphs plot.
    pub graph_metric: GraphMetric,
    /// How those graphs are painted.
    pub graph_style: UiGraphStyle,
    /// How many seconds of history the graphs display.
    pub graph_window_secs: f32,
    /// Uncommitted exact text for the graph window.
    pub graph_window_input: String,
    /// Invalid graph window input, if any.
    pub graph_window_error: Option<String>,
    /// Log-level filter for the console.
    pub min_level: log::LevelFilter,
    /// Uncommitted text for each editable field, keyed by entity, type and
    /// field id.
    ///
    /// Kept in the resource rather than in a widget so the field survives the
    /// panel's rebuild throttling.
    pub field_buffers: std::collections::HashMap<crate::panels::edit::FieldKey, String>,
    /// The message from the last failed edit, shown under the components.
    pub last_error: Option<String>,
    /// Set whenever something changed that the panels should redraw for.
    ///
    /// The rebuild cadence lives in the debug UI system; this
    /// flag is the debug state's single place to record that an interaction
    /// changed something.
    pub dirty: bool,
    /// The toggle key.
    pub toggle_key: winit::keyboard::KeyCode,
    /// Whether the toggle key was down on the previous frame, for edge
    /// detection.
    ///
    /// Lives here rather than in a separate resource because the ECS has no
    /// `IntoSystem` impl taking two `ResMut` parameters, so a toggle system
    /// cannot update two resources at once.
    toggle_was_pressed: bool,
    /// Whether the debug overlay is being shown.
    ///
    /// Kept separate from the legacy overlay state so the debug UI can
    /// be toggled independently.
    pub next_visible: bool,
    /// Per-panel visibility for the debug overlay.
    ///
    /// The legacy panel array is kept separate, letting the debug UI
    /// start with just Performance while the legacy layout
    /// keeps all five windows available for comparison.
    pub next_panels: [bool; PANEL_COUNT],
    /// The debug overlay's toggle key.
    pub next_toggle_key: winit::keyboard::KeyCode,
    /// Whether the debug toggle key was down on the previous frame, for edge
    /// detection.
    next_toggle_was_pressed: bool,
    /// Per-key edge state for the F1–F10 debug shortcuts.
    shortcut_was_pressed: [bool; 9],
    /// Whether the shortcut help window is open.
    pub help_visible: bool,
    /// Whether a host owns the overlay root's visibility.
    ///
    /// The editor adopts the panel windows into its own dock and keeps the
    /// overlay toolbar hidden, so the debug system must not show the root just
    /// because `next_visible` is set for panel refreshes.
    pub root_managed: bool,
}

impl DebugUiState {
    /// A fresh state with every panel visible and nothing selected.
    ///
    /// The overlay itself starts hidden, and its overlay panel set starts with
    /// every panel closed.
    ///
    /// ```
    /// use ignit_debug_ui::state::{DebugUiState, PanelId};
    /// use winit::keyboard::KeyCode;
    ///
    /// let mut state = DebugUiState::new(KeyCode::F1);
    /// assert!(!state.visible);
    /// state.toggle_visibility();
    /// assert!(state.is_panel_visible(PanelId::Performance));
    /// ```
    pub fn new(toggle_key: winit::keyboard::KeyCode) -> Self {
        Self {
            visible: false,
            panels: [true; PANEL_COUNT],
            active_tab: 0,
            selected: None,
            animation_entity: None,
            audio_entity: None,
            expanded: HashSet::new(),
            expanded_details: HashSet::new(),
            filter: String::new(),
            graph_series: BTreeSet::new(),
            graph_metric: GraphMetric::Last,
            graph_style: UiGraphStyle::default(),
            graph_window_secs: DEFAULT_GRAPH_WINDOW_SECS,
            graph_window_input: format_seconds(DEFAULT_GRAPH_WINDOW_SECS),
            graph_window_error: None,
            min_level: log::LevelFilter::Info,
            field_buffers: std::collections::HashMap::new(),
            last_error: None,
            dirty: true,
            toggle_key,
            toggle_was_pressed: false,
            next_visible: false,
            next_panels: [false; PANEL_COUNT],
            next_toggle_key: toggle_key,
            next_toggle_was_pressed: false,
            shortcut_was_pressed: [false; 9],
            help_visible: false,
            root_managed: false,
        }
    }

    fn set_graph_window(&mut self, seconds: f32) {
        let seconds = seconds.clamp(MIN_GRAPH_WINDOW_SECS, MAX_GRAPH_WINDOW_SECS);
        self.graph_window_secs = seconds;
        self.graph_window_input = format_seconds(seconds);
        self.graph_window_error = None;
        self.dirty = true;
    }

    /// The uncommitted text for an editable field.
    ///
    /// `current` is the component's present value, used until the user types
    /// something, so the field is pre-filled rather than blank. Kept in the
    /// resource so the text survives the panel's rebuild throttling.
    pub fn field_buffer(&self, key: &crate::panels::edit::FieldKey, current: &str) -> String {
        self.field_buffers
            .get(key)
            .cloned()
            .unwrap_or_else(|| current.to_string())
    }

    /// Whether `panel` should be drawn.
    pub fn is_panel_visible(&self, panel: PanelId) -> bool {
        self.visible && self.panel_enabled(panel)
    }

    /// Whether the debug overlay's `panel` should be drawn.
    pub fn is_next_panel_visible(&self, panel: PanelId) -> bool {
        self.next_visible && self.next_panels[panel.index()]
    }

    fn panel_enabled(&self, panel: PanelId) -> bool {
        self.panels[panel.index()]
    }

    fn set_panel_enabled(&mut self, panel: PanelId, enabled: bool) {
        self.panels[panel.index()] = enabled;
    }

    fn next_panel_enabled(&self, panel: PanelId) -> bool {
        self.next_panels[panel.index()]
    }

    fn set_next_panel_enabled(&mut self, panel: PanelId, enabled: bool) {
        self.next_panels[panel.index()] = enabled;
    }

    /// Whether `entity`'s component list is expanded.
    pub fn is_expanded(&self, entity: Entity) -> bool {
        self.expanded.contains(&entity)
    }

    /// Whether the toggle key was down on the previous frame.
    pub fn toggle_was_pressed(&self) -> bool {
        self.toggle_was_pressed
    }

    /// Records the toggle key's state for the next frame's edge detection.
    pub fn set_toggle_was_pressed(&mut self, pressed: bool) {
        self.toggle_was_pressed = pressed;
    }

    /// Flips the overlay's visibility, logging the new state.
    pub fn toggle_visibility(&mut self) {
        // Always hide/show, preserving the current panel selection. The
        // toolbar is the explicit way to open additional panels.
        self.visible = !self.visible;
        self.dirty = true;
    }

    /// Whether the debug toggle key was down on the previous frame.
    pub fn next_toggle_was_pressed(&self) -> bool {
        self.next_toggle_was_pressed
    }

    /// Records the debug toggle key's state for the next frame's edge
    /// detection.
    pub fn set_next_toggle_was_pressed(&mut self, pressed: bool) {
        self.next_toggle_was_pressed = pressed;
    }

    /// Flips the debug overlay's visibility.
    pub fn toggle_next_visibility(&mut self) {
        self.next_visible = !self.next_visible;
        self.dirty = true;
    }

    /// Whether shortcut `index` was down on the previous frame.
    pub fn shortcut_was_pressed(&self, index: usize) -> bool {
        self.shortcut_was_pressed
            .get(index)
            .copied()
            .unwrap_or(false)
    }

    /// Records shortcut `index` for the next frame's edge detection.
    pub fn set_shortcut_was_pressed(&mut self, index: usize, pressed: bool) {
        if let Some(state) = self.shortcut_was_pressed.get_mut(index) {
            *state = pressed;
        }
    }

    /// Flips the shortcut help window.
    pub fn toggle_help(&mut self) {
        self.help_visible = !self.help_visible;
        self.dirty = true;
    }

    /// Closes the shortcut help window.
    pub fn hide_help(&mut self) {
        if self.help_visible {
            self.help_visible = false;
            self.dirty = true;
        }
    }

    /// Applies a message to this state.
    ///
    /// Kept separate from the view so the panels stay pure functions of the
    /// ECS.
    pub fn apply(&mut self, message: &DebugMessage) {
        match message {
            DebugMessage::SetTab(tab) => {
                self.active_tab = *tab;
                self.dirty = true;
            }
            DebugMessage::SelectEntity(entity) => {
                // Moving the selection collapses the entity that was selected
                // before, since its fields are no longer shown. Clicking the
                // selected row again sends `None`, which also collapses it.
                if self.selected != *entity
                    && let Some(previous) = self.selected
                {
                    self.expanded.remove(&previous);
                    self.expanded_details.clear();
                    self.last_error = None;
                }

                self.selected = *entity;
                // Expand on select so the components are immediately visible.
                if let Some(entity) = *entity {
                    self.expanded.insert(entity);
                }
                self.dirty = true;
            }
            DebugMessage::SelectAnimationEntity(entity) => {
                self.animation_entity = *entity;
                self.dirty = true;
            }
            DebugMessage::SelectAudioEntity(entity) => {
                self.audio_entity = *entity;
                self.dirty = true;
            }
            DebugMessage::ToggleEntity(entity) => {
                if !self.expanded.remove(entity) {
                    self.expanded.insert(*entity);
                }
                self.dirty = true;
            }
            DebugMessage::SetFilter(filter) => {
                self.filter = filter.clone();
                self.dirty = true;
            }
            DebugMessage::ToggleGraphSeries(series) => {
                let valid = match series {
                    GraphSeries::Stage(stage) => *stage < TIMING_STAGES.len(),
                    GraphSeries::Physics2D(metric) | GraphSeries::Physics3D(metric) => {
                        *metric < PhysicsTimingMetric::COUNT
                    }
                    GraphSeries::Fps | GraphSeries::Cdt => true,
                };

                if valid {
                    if !self.graph_series.remove(series) {
                        self.graph_series.insert(*series);
                    }
                    self.dirty = true;
                }
            }
            DebugMessage::SetGraphMetric(metric) => {
                self.graph_metric = *metric;
                self.dirty = true;
            }
            DebugMessage::SetGraphStyle(style) => {
                self.graph_style = *style;
                self.dirty = true;
            }
            DebugMessage::SetGraphWindow(seconds) => {
                self.set_graph_window(*seconds);
                self.dirty = true;
            }
            DebugMessage::EditGraphWindow(text) => {
                self.graph_window_input = text.clone();
                self.graph_window_error = None;
                self.dirty = true;
            }
            DebugMessage::ApplyGraphWindow => match self.graph_window_input.trim().parse::<f32>() {
                Ok(seconds)
                    if seconds.is_finite()
                        && (MIN_GRAPH_WINDOW_SECS..=MAX_GRAPH_WINDOW_SECS).contains(&seconds) =>
                {
                    self.set_graph_window(seconds);
                }
                Ok(_) => {
                    self.graph_window_error = Some(format!(
                        "window must be between {MIN_GRAPH_WINDOW_SECS} and {MAX_GRAPH_WINDOW_SECS}s"
                    ));
                    self.dirty = true;
                }
                Err(_) => {
                    self.graph_window_error = Some("window must be a number".to_string());
                    self.dirty = true;
                }
            },
            DebugMessage::SetMinLevel(level) => {
                self.min_level = *level;
                self.dirty = true;
            }
            DebugMessage::ClearLog => {
                self.dirty = true;
            }
            DebugMessage::EditField(key, text) => {
                self.field_buffers.insert(key.clone(), text.clone());
                self.dirty = true;
            }
            DebugMessage::ApplyField(_) => {
                // The apply itself happens in `handle_debug_message_world`, which
                // is the only place with both the world and the panel state.
                self.dirty = true;
            }
            DebugMessage::SetNumericField(_, _) => {
                // Applied in `handle_debug_message`, which has the world.
                self.dirty = true;
            }
            DebugMessage::AddModelInstance(_) | DebugMessage::RemoveModelInstance { .. } => {
                // Applied in `handle_debug_message`, which has the world.
                self.dirty = true;
            }
            DebugMessage::DespawnEntity(_) => {
                // Applied in `handle_debug_message`, which has the world.
                self.dirty = true;
            }
            DebugMessage::TogglePanel(panel) => {
                let enabled = self.panel_enabled(*panel);
                self.set_panel_enabled(*panel, !enabled);
                self.dirty = true;
            }
            DebugMessage::HidePanel(panel) => {
                self.set_panel_enabled(*panel, false);
                self.dirty = true;
            }
            DebugMessage::ToggleNextPanel(panel) => {
                let enabled = self.next_panel_enabled(*panel);
                self.set_next_panel_enabled(*panel, !enabled);
                self.dirty = true;
            }
            DebugMessage::HideNextPanel(panel) => {
                self.set_next_panel_enabled(*panel, false);
                self.dirty = true;
            }
            DebugMessage::ShowDebugUi => {
                self.visible = true;
                self.panels = [true; PANEL_COUNT];
                self.dirty = true;
            }
            DebugMessage::HideDebugUi => {
                self.visible = false;
                self.dirty = true;
            }
            DebugMessage::HideDebugUiNext => {
                self.next_visible = false;
                self.dirty = true;
            }
            DebugMessage::SetAntiAliasing(_)
            | DebugMessage::SetSmaaQuality(_)
            | DebugMessage::SetRenderScale(_)
            | DebugMessage::SetRenderScalePercent(_)
            | DebugMessage::SetAdaptiveRenderScale(_)
            | DebugMessage::SetPerformanceTargetFps(_)
            | DebugMessage::SetFrameCapEnabled(_)
            | DebugMessage::SetFrameCapFps(_)
            | DebugMessage::SetVsync(_)
            | DebugMessage::SetExposure(_)
            | DebugMessage::SetBloomEnabled(_)
            | DebugMessage::SetDeferredEnabled(_)
            | DebugMessage::SetReflectionsEnabled(_)
            | DebugMessage::SetReflectionIntensity(_)
            | DebugMessage::SetDither(_)
            | DebugMessage::SetPerformanceLogging(_)
            | DebugMessage::SetPerformanceCsv(_)
            | DebugMessage::SetDebugOverlay(_)
            | DebugMessage::SetDebugBounds(_)
            | DebugMessage::SetDebugFrustum(_)
            | DebugMessage::SetDebugLights(_)
            | DebugMessage::SetDebugWireframe(_)
            | DebugMessage::SetDebugGridAxes(_)
            | DebugMessage::SetDebugShadowFrusta(_)
            | DebugMessage::SetDebugSelection(_)
            | DebugMessage::SetDebugBones(_)
            | DebugMessage::SetDebugWeights(_)
            | DebugMessage::SetAnimationWeightJoint { .. }
            | DebugMessage::SetAnimationSkinning { .. }
            | DebugMessage::SetDebugShadowLayer(_)
            | DebugMessage::SetShadowPcf(_)
            | DebugMessage::SetSkyHours(_)
            | DebugMessage::SetSkyAzimuth(_)
            | DebugMessage::SetSkySpeed(_)
            | DebugMessage::SetSkyPaused(_)
            | DebugMessage::SetBloomThreshold(_)
            | DebugMessage::SetBloomIntensity(_)
            | DebugMessage::SetContrast(_)
            | DebugMessage::SetLightGlare(_)
            | DebugMessage::SetGlareStars(_)
            | DebugMessage::SetGlareArms(_)
            | DebugMessage::SetGlareStarInner(_)
            | DebugMessage::SetGlareStarOuter(_)
            | DebugMessage::SetGlareStarLength(_)
            | DebugMessage::SetProjection(_)
            | DebugMessage::SetOrthoForwardMode(_)
            | DebugMessage::SetVolumetricsEnabled(_)
            | DebugMessage::SetVolumetricDensity(_)
            | DebugMessage::SetVolumetricHeightBase(_)
            | DebugMessage::SetVolumetricHeightDensity(_)
            | DebugMessage::SetVolumetricHeightFalloff(_)
            | DebugMessage::SetVolumetricScattering(_)
            | DebugMessage::SetVolumetricExtinction(_)
            | DebugMessage::SetVolumetricEnvironmentIntensity(_)
            | DebugMessage::SetVolumetricAnisotropy(_)
            | DebugMessage::SetVolumetricMaxDistance(_)
            | DebugMessage::SetVolumetricTemporalHistory(_)
            | DebugMessage::SetVolumetricQuality(_)
            | DebugMessage::SetCloudMode(_)
            | DebugMessage::SetCloudCoverage(_)
            | DebugMessage::SetCloudSoftness(_)
            | DebugMessage::SetCloudDensity(_)
            | DebugMessage::SetCloudCellSize(_)
            | DebugMessage::SetCloudAltitude(_)
            | DebugMessage::SetCloudThickness(_)
            | DebugMessage::SetCloudDetail(_)
            | DebugMessage::SetCloudSunStrength(_)
            | DebugMessage::SetCloudQuality(_)
            | DebugMessage::SetCloudTemporalHistory(_)
            | DebugMessage::SetCloudShadowStrength(_)
            | DebugMessage::SetCloudWindSpeed(_)
            | DebugMessage::SetCloudWindDirection(_)
            | DebugMessage::SetAnimationPlaying { .. }
            | DebugMessage::SetAnimationLooping { .. }
            | DebugMessage::SetAnimationSpeed { .. }
            | DebugMessage::SetAnimationTime { .. }
            | DebugMessage::PlayAnimationClip { .. }
            | DebugMessage::SetDebugView(_)
            | DebugMessage::SetDebugChannel { .. }
            | DebugMessage::SetDebugExposure(_)
            | DebugMessage::SetDebugBloomMip(_)
            | DebugMessage::SetDebugVolumeSlice(_)
            | DebugMessage::SetDebugPointFace(_)
            | DebugMessage::SetLightCamera(_) => {
                // Applied in `handle_debug_message`, which has the world.
                self.dirty = true;
            }
        }
    }

    /// Truncates a component's rendered value to [`VALUE_PREVIEW_CHARS`],
    /// marking the cut with an ellipsis.
    pub fn preview(value: &str) -> String {
        if value.chars().count() <= VALUE_PREVIEW_CHARS {
            return value.to_string();
        }

        let mut preview = value.chars().take(VALUE_PREVIEW_CHARS).collect::<String>();
        preview.push('…');
        preview
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panels_start_visible_but_the_overlay_starts_hidden() {
        let state = DebugUiState::new(winit::keyboard::KeyCode::F1);

        assert!(!state.visible);
        assert!(!state.is_panel_visible(PanelId::Performance));
        assert!(state.panels[1], "ECS panel enabled");
        assert_eq!(state.panels.len(), PANEL_COUNT);
    }

    #[test]
    fn overlay_toggles_independently() {
        let mut state = DebugUiState::new(winit::keyboard::KeyCode::F1);
        state.next_toggle_key = winit::keyboard::KeyCode::F2;
        state.next_panels[PanelId::Performance.index()] = true;

        state.toggle_visibility();
        state.toggle_next_visibility();

        assert!(state.visible);
        assert!(state.next_visible);
        assert!(state.is_panel_visible(PanelId::Performance));
        assert!(state.is_next_panel_visible(PanelId::Performance));

        state.toggle_visibility();

        assert!(!state.visible);
        assert!(state.next_visible);
        assert!(!state.is_panel_visible(PanelId::Performance));
        assert!(state.is_next_panel_visible(PanelId::Performance));
    }

    #[test]
    fn the_new_overlay_starts_with_no_panels_open() {
        let mut state = DebugUiState::new(winit::keyboard::KeyCode::F1);
        state.next_visible = true;

        assert!(!state.is_next_panel_visible(PanelId::Performance));
        assert!(!state.is_next_panel_visible(PanelId::Ecs));
        assert!(!state.is_next_panel_visible(PanelId::Console));
        assert!(!state.is_next_panel_visible(PanelId::Rendering));
        assert!(!state.is_next_panel_visible(PanelId::Animation));

        state.apply(&DebugMessage::ToggleNextPanel(PanelId::Animation));
        assert!(state.is_next_panel_visible(PanelId::Animation));
        state.apply(&DebugMessage::HideNextPanel(PanelId::Animation));
        assert!(!state.is_next_panel_visible(PanelId::Animation));
    }

    #[test]
    fn rendering_panel_can_be_hidden_and_preserved() {
        let mut state = DebugUiState::new(winit::keyboard::KeyCode::F1);
        state.visible = true;

        assert!(state.is_panel_visible(PanelId::Rendering));

        state.apply(&DebugMessage::HidePanel(PanelId::Rendering));
        assert!(!state.is_panel_visible(PanelId::Rendering));

        state.toggle_visibility();
        assert!(!state.visible);
        state.toggle_visibility();
        assert!(state.visible);
        assert!(!state.is_panel_visible(PanelId::Rendering));
    }

    #[test]
    fn showing_the_overlay_reveals_enabled_panels() {
        let mut state = DebugUiState::new(winit::keyboard::KeyCode::F1);
        state.visible = true;

        assert!(state.is_panel_visible(PanelId::Performance));

        // A panel the user dismissed stays hidden even once re-shown.
        state.apply(&DebugMessage::TogglePanel(PanelId::Performance));
        assert!(!state.is_panel_visible(PanelId::Performance));

        state.visible = true;
        assert!(!state.is_panel_visible(PanelId::Performance));
    }

    #[test]
    fn selecting_an_entity_expands_it() {
        let mut state = DebugUiState::new(winit::keyboard::KeyCode::F1);
        let entity = Entity::new(7, 0);

        assert!(!state.is_expanded(entity));
        state.apply(&DebugMessage::SelectEntity(Some(entity)));
        assert!(state.is_expanded(entity));
        assert_eq!(state.selected, Some(entity));

        state.apply(&DebugMessage::ToggleEntity(entity));
        assert!(!state.is_expanded(entity));

        // The ECS panel sends `None` when the selected row is clicked again.
        state.apply(&DebugMessage::SelectEntity(None));
        assert_eq!(state.selected, None);
        assert!(
            !state.is_expanded(entity),
            "deselecting collapses the entry it expanded"
        );
    }

    #[test]
    fn moving_the_selection_collapses_the_previous_entity() {
        let mut state = DebugUiState::new(winit::keyboard::KeyCode::F1);
        let first = Entity::new(1, 0);
        let second = Entity::new(2, 0);

        state.apply(&DebugMessage::SelectEntity(Some(first)));
        state.last_error = Some("stale error".to_string());

        state.apply(&DebugMessage::SelectEntity(Some(second)));

        assert_eq!(state.selected, Some(second));
        assert!(!state.is_expanded(first), "the old selection collapses");
        assert!(state.is_expanded(second), "the new selection expands");
        assert_eq!(state.last_error, None, "errors belong to the old entity");
    }

    #[test]
    fn graph_series_toggle_and_ignore_out_of_range_stages() {
        let mut state = DebugUiState::new(winit::keyboard::KeyCode::F1);
        assert!(
            state.graph_series.is_empty(),
            "no series is pinned by default"
        );

        state.apply(&DebugMessage::ToggleGraphSeries(GraphSeries::Stage(2)));
        assert!(state.graph_series.contains(&GraphSeries::Stage(2)));

        state.apply(&DebugMessage::ToggleGraphSeries(GraphSeries::Stage(2)));
        assert!(!state.graph_series.contains(&GraphSeries::Stage(2)));

        state.apply(&DebugMessage::ToggleGraphSeries(GraphSeries::Fps));
        assert!(state.graph_series.contains(&GraphSeries::Fps));

        state.apply(&DebugMessage::ToggleGraphSeries(GraphSeries::Stage(
            TIMING_STAGES.len(),
        )));
        assert!(
            !state
                .graph_series
                .contains(&GraphSeries::Stage(TIMING_STAGES.len())),
            "out-of-range stages are ignored"
        );

        let last_metric = PhysicsTimingMetric::COUNT - 1;
        state.apply(&DebugMessage::ToggleGraphSeries(GraphSeries::Physics2D(
            last_metric,
        )));
        assert!(
            state
                .graph_series
                .contains(&GraphSeries::Physics2D(last_metric))
        );
        state.apply(&DebugMessage::ToggleGraphSeries(GraphSeries::Physics3D(
            PhysicsTimingMetric::COUNT,
        )));
        assert!(
            !state
                .graph_series
                .contains(&GraphSeries::Physics3D(PhysicsTimingMetric::COUNT)),
            "out-of-range physics metrics are ignored"
        );
    }

    #[test]
    fn graph_window_accepts_a_valid_number_and_rejects_bad_input() {
        let mut state = DebugUiState::new(winit::keyboard::KeyCode::F1);
        assert_eq!(state.graph_window_secs, DEFAULT_GRAPH_WINDOW_SECS);

        state.apply(&DebugMessage::EditGraphWindow("25.5".to_string()));
        state.apply(&DebugMessage::ApplyGraphWindow);
        assert_eq!(state.graph_window_secs, 25.5);
        assert!(state.graph_window_error.is_none());

        state.apply(&DebugMessage::EditGraphWindow("100".to_string()));
        state.apply(&DebugMessage::ApplyGraphWindow);
        assert_eq!(state.graph_window_secs, 25.5, "last valid value stays");
        assert!(state.graph_window_error.is_some());

        state.apply(&DebugMessage::EditGraphWindow("nope".to_string()));
        state.apply(&DebugMessage::ApplyGraphWindow);
        assert!(state.graph_window_error.is_some());
    }

    #[test]
    fn slider_window_values_are_clamped() {
        let mut state = DebugUiState::new(winit::keyboard::KeyCode::F1);

        state.apply(&DebugMessage::SetGraphWindow(0.1));
        assert_eq!(state.graph_window_secs, MIN_GRAPH_WINDOW_SECS);

        state.apply(&DebugMessage::SetGraphWindow(1000.0));
        assert_eq!(state.graph_window_secs, MAX_GRAPH_WINDOW_SECS);
    }

    #[test]
    fn graph_metric_defaults_to_last_and_can_change() {
        let mut state = DebugUiState::new(winit::keyboard::KeyCode::F1);
        assert_eq!(state.graph_metric, GraphMetric::Last);

        state.apply(&DebugMessage::SetGraphMetric(GraphMetric::All));
        assert_eq!(state.graph_metric, GraphMetric::All);
    }

    #[test]
    fn graph_style_defaults_to_bars_and_can_change() {
        let mut state = DebugUiState::new(winit::keyboard::KeyCode::F1);
        assert_eq!(state.graph_style, UiGraphStyle::Bars);

        state.apply(&DebugMessage::SetGraphStyle(UiGraphStyle::Area));
        assert_eq!(state.graph_style, UiGraphStyle::Area);
    }

    #[test]
    fn hiding_a_panel_only_hides_that_panel() {
        let mut state = DebugUiState::new(winit::keyboard::KeyCode::F1);
        state.visible = true;
        state.apply(&DebugMessage::HidePanel(PanelId::Ecs));

        assert!(state.visible, "the overlay itself stays open");
        assert!(!state.is_panel_visible(PanelId::Ecs));
        assert!(state.is_panel_visible(PanelId::Performance));
    }

    #[test]
    fn showing_the_overlay_again_preserves_closed_panels() {
        let mut state = DebugUiState::new(winit::keyboard::KeyCode::F1);
        state.apply(&DebugMessage::HidePanel(PanelId::Console));

        state.toggle_visibility();
        assert!(state.visible);
        assert!(!state.is_panel_visible(PanelId::Console));
    }

    #[test]
    fn mobile_show_message_reopens_every_panel() {
        let mut state = DebugUiState::new(winit::keyboard::KeyCode::F1);
        state.visible = true;
        state.panels = [false; PANEL_COUNT];

        state.apply(&DebugMessage::ShowDebugUi);

        assert!(state.visible);
        assert!(state.panels.iter().all(|visible| *visible));
        assert!(state.is_panel_visible(PanelId::Performance));
    }

    #[test]
    fn hiding_the_overlay_hides_every_panel() {
        let mut state = DebugUiState::new(winit::keyboard::KeyCode::F1);
        state.apply(&DebugMessage::ShowDebugUi);
        assert!(state.is_panel_visible(PanelId::Performance));

        state.apply(&DebugMessage::HideDebugUi);

        assert!(!state.visible);
        assert!(!state.is_panel_visible(PanelId::Performance));
        assert!(!state.is_panel_visible(PanelId::Rendering));
    }

    #[test]
    fn panel_ids_round_trip_through_their_index() {
        for index in 0..PANEL_COUNT {
            let panel = PanelId::from_index(index).expect("index maps to a panel");
            assert_eq!(panel.index(), index);
            assert!(!panel.title().is_empty());
        }

        assert_eq!(PanelId::from_index(PANEL_COUNT), None);
    }

    #[test]
    fn preview_truncates_on_a_char_boundary() {
        // Multi-byte characters, so a byte-based cut would land mid-codepoint.
        let preview = DebugUiState::preview(&"αβγδε".repeat(100));
        assert_eq!(preview.chars().count(), VALUE_PREVIEW_CHARS + 1);
        assert!(preview.ends_with('…'));

        // A value that fits is returned untouched.
        assert_eq!(DebugUiState::preview("short"), "short");
    }
}
