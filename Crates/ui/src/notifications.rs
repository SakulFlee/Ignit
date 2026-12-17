//! Engine-level notification overlay.
//!
//! Games post [`UiNotification`] values into the [`UiNotifications`] resource;
//! the UI update pass paints the active cards on top of every root. The
//! overlay is draw-list only: it has no ECS node, never takes part in layout,
//! and never captures pointer input.
//!
//! Notifications are keyed for coalescing. Posting the same key again while
//! the previous entry is still visible refreshes it and increments a repeat
//! counter instead of stacking duplicates, which keeps repeated engine
//! warnings from flooding the screen.

use ignit_ecs::{Entity, World};
use serde::{Deserialize, Serialize};

use crate::draw::{UiDrawCommand, UiDrawList};
use crate::forest::UiForest;
use crate::geometry::{UiPoint, UiRect};
use crate::layout_engine::UiTextMeasure;
use crate::node::UiView;
use crate::style::{UiResolvedTextStyle, UiRgba, UiTextStyle, UiTextWrap, UiTheme, UiThemes};

const HEADER_HEIGHT: f32 = 24.0;
const SLIDE_DISTANCE: f32 = 28.0;
const FADE_OUT_SECONDS: f32 = 0.25;
const FADE_SECONDS: f32 = 0.18;

/// Visual severity of a notification.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum UiNotificationSeverity {
    #[default]
    /// Informational message.
    Info,
    /// Success message.
    Success,
    /// Warning message.
    Warning,
    /// Critical/error message.
    Critical,
    /// Debug message.
    Debug,
}

impl UiNotificationSeverity {
    /// Theme token used for the header bar.
    pub fn token(self) -> &'static str {
        match self {
            Self::Info => "info",
            Self::Success => "success",
            Self::Warning => "warning",
            Self::Critical => "danger",
            Self::Debug => "debug",
        }
    }

    /// Uppercase label painted in the header bar.
    pub fn label(self) -> &'static str {
        match self {
            Self::Info => "INFO",
            Self::Success => "SUCCESS",
            Self::Warning => "WARNING",
            Self::Critical => "CRITICAL",
            Self::Debug => "DEBUG",
        }
    }

    fn fallback(self) -> UiRgba {
        match self {
            Self::Info => [0.26, 0.62, 0.92, 1.0],
            Self::Success => [0.30, 0.70, 0.50, 1.0],
            Self::Warning => [0.92, 0.70, 0.22, 1.0],
            Self::Critical => [0.92, 0.32, 0.36, 1.0],
            Self::Debug => [0.52, 0.55, 0.64, 1.0],
        }
    }
}

/// Viewport anchor for the notification stack. Covers the four cardinals and
/// four intercardinals.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum UiNotificationPlacement {
    /// Top-left corner of the viewport.
    TopLeft,
    /// Top center of the viewport.
    Top,
    #[default]
    /// Top-right corner of the viewport.
    TopRight,
    /// Right edge, vertically centered.
    Right,
    /// Bottom-right corner of the viewport.
    BottomRight,
    /// Bottom center of the viewport.
    Bottom,
    /// Bottom-left corner of the viewport.
    BottomLeft,
    /// Left edge, vertically centered.
    Left,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HorizontalAnchor {
    Left,
    Center,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum VerticalAnchor {
    Top,
    Center,
    Bottom,
}

impl UiNotificationPlacement {
    fn anchors(self) -> (HorizontalAnchor, VerticalAnchor) {
        use HorizontalAnchor::{Center as HCenter, Left as HLeft, Right as HRight};
        use VerticalAnchor::{Bottom as VBottom, Center as VCenter, Top as VTop};
        match self {
            Self::TopLeft => (HLeft, VTop),
            Self::Top => (HCenter, VTop),
            Self::TopRight => (HRight, VTop),
            Self::Right => (HRight, VCenter),
            Self::BottomRight => (HRight, VBottom),
            Self::Bottom => (HCenter, VBottom),
            Self::BottomLeft => (HLeft, VBottom),
            Self::Left => (HLeft, VCenter),
        }
    }

    /// Cycles through the eight anchors; useful for settings UI.
    pub fn next(self) -> Self {
        match self {
            Self::TopLeft => Self::Top,
            Self::Top => Self::TopRight,
            Self::TopRight => Self::Right,
            Self::Right => Self::BottomRight,
            Self::BottomRight => Self::Bottom,
            Self::Bottom => Self::BottomLeft,
            Self::BottomLeft => Self::Left,
            Self::Left => Self::TopLeft,
        }
    }
}

/// One transient notification card.
#[derive(Clone, Debug)]
pub struct UiNotification {
    /// Optional coalescing key. Entries with the same key collapse into one.
    pub key: Option<String>,
    /// Visual severity and header colour token.
    pub severity: UiNotificationSeverity,
    /// Card title.
    pub title: String,
    /// Card body message.
    pub message: String,
    /// Seconds the card stays visible. Values at or below zero are sticky.
    pub duration: f32,
    /// How many times this keyed notification has been posted.
    pub repeat: u32,
    /// Accumulated seconds spent with a painted slot. Hidden entries pause
    /// instead of aging, so nothing expires while queued below the stack.
    pub(crate) visible_time: f64,
}

impl UiNotification {
    /// Creates a notification with default key, duration, and repeat count.
    pub fn new(
        severity: UiNotificationSeverity,
        title: impl Into<String>,
        message: impl Into<String>,
    ) -> Self {
        Self {
            key: None,
            severity,
            title: title.into(),
            message: message.into(),
            duration: 5.0,
            repeat: 1,
            visible_time: 0.0,
        }
    }

    /// Creates an info notification.
    pub fn info(title: impl Into<String>, message: impl Into<String>) -> Self {
        Self::new(UiNotificationSeverity::Info, title, message)
    }

    /// Creates a success notification.
    pub fn success(title: impl Into<String>, message: impl Into<String>) -> Self {
        Self::new(UiNotificationSeverity::Success, title, message)
    }

    /// Creates a warning notification.
    pub fn warning(title: impl Into<String>, message: impl Into<String>) -> Self {
        Self::new(UiNotificationSeverity::Warning, title, message)
    }

    /// Creates a critical notification.
    pub fn critical(title: impl Into<String>, message: impl Into<String>) -> Self {
        Self::new(UiNotificationSeverity::Critical, title, message)
    }

    /// Creates a debug notification.
    pub fn debug(title: impl Into<String>, message: impl Into<String>) -> Self {
        Self::new(UiNotificationSeverity::Debug, title, message)
    }

    /// Collapses repeated posts of the same key into one card.
    pub fn key(mut self, key: impl Into<String>) -> Self {
        self.key = Some(key.into());
        self
    }

    /// Sets how long the card stays visible in seconds.
    pub fn duration(mut self, seconds: f32) -> Self {
        self.duration = seconds;
        self
    }

    /// Keeps the card visible until it is dismissed or evicted.
    pub fn sticky(mut self) -> Self {
        self.duration = 0.0;
        self
    }

    fn is_expired(&self) -> bool {
        self.duration > 0.0 && self.visible_time >= self.duration as f64
    }
}

/// Queue of active notifications. Inserted by [`crate::init`].
#[derive(Clone, Debug)]
pub struct UiNotifications {
    entries: Vec<UiNotification>,
    time: f64,
    /// Maximum number of cards painted at once.
    pub max_visible: usize,
    /// Maximum number of queued cards. Overflow beyond this drops the oldest
    /// entry; hidden cards otherwise wait for a free slot without aging.
    pub max_queued: usize,
    /// Maximum card width in logical pixels.
    pub width: f32,
    /// Distance between the stack and the viewport edge.
    pub margin: f32,
    /// Vertical distance between cards.
    pub gap: f32,
    /// Duration used by [`UiNotifications::notify`].
    pub default_duration: f32,
    /// Viewport anchor for the notification stack.
    pub placement: UiNotificationPlacement,
}

impl Default for UiNotifications {
    fn default() -> Self {
        Self {
            entries: Vec::with_capacity(16),
            time: 0.0,
            max_visible: 6,
            max_queued: 32,
            width: 340.0,
            margin: 16.0,
            gap: 8.0,
            default_duration: 5.0,
            placement: UiNotificationPlacement::default(),
        }
    }
}

impl UiNotifications {
    /// Pre-allocates storage for `capacity` entries. The system-notice path can
    /// use this so showing a fixed engine message does not grow the queue.
    pub fn with_capacity(capacity: usize) -> Self {
        Self {
            entries: Vec::with_capacity(capacity),
            ..Self::default()
        }
    }

    /// Posts a notification, coalescing by key when one is set.
    pub fn post(&mut self, notification: UiNotification) {
        if let Some(key) = notification.key.as_deref()
            && let Some(existing) = self
                .entries
                .iter_mut()
                .find(|entry| entry.key.as_deref() == Some(key))
        {
            existing.severity = notification.severity;
            existing.title = notification.title;
            existing.message = notification.message;
            existing.duration = notification.duration;
            existing.repeat = existing.repeat.saturating_add(1);
            existing.visible_time = 0.0;
            return;
        }
        self.entries.push(notification);
        self.evict();
    }

    /// Convenience wrapper using [`Self::default_duration`].
    pub fn notify(
        &mut self,
        severity: UiNotificationSeverity,
        title: impl Into<String>,
        message: impl Into<String>,
    ) {
        let duration = self.default_duration;
        self.post(UiNotification::new(severity, title, message).duration(duration));
    }

    /// Advances the clock and accumulates time only for cards that occupy a
    /// painted slot. Cards pushed out of the stack pause and resume from their
    /// accumulated time when promoted again.
    pub fn advance(&mut self, delta_seconds: f64) {
        if delta_seconds > 0.0 {
            self.time += delta_seconds;
        } else {
            self.prune();
            return;
        }
        if self.entries.is_empty() {
            return;
        }

        let mut visible = Vec::new();
        let mut slots = self.max_visible;
        for (index, entry) in self.entries.iter().enumerate().rev() {
            if slots == 0 {
                break;
            }
            if entry.is_expired() {
                continue;
            }
            visible.push(index);
            slots -= 1;
        }
        for index in visible {
            self.entries[index].visible_time += delta_seconds;
        }
        self.prune();
    }

    /// Current notification clock in seconds.
    pub fn time(&self) -> f64 {
        self.time
    }

    /// Every queued entry, oldest first.
    pub fn entries(&self) -> &[UiNotification] {
        &self.entries
    }

    /// Entries that are currently visible, bounded by [`Self::max_visible`].
    pub fn visible(&self) -> impl Iterator<Item = &UiNotification> {
        self.entries
            .iter()
            .rev()
            .filter(|entry| !entry.is_expired())
            .take(self.max_visible)
    }

    /// Number of queued cards that do not currently have a visible slot.
    pub fn hidden_count(&self) -> usize {
        self.entries
            .iter()
            .filter(|entry| !entry.is_expired())
            .count()
            .saturating_sub(self.max_visible)
    }

    /// Whether no notifications are queued.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Number of queued notifications.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Removes a keyed entry, including a sticky one.
    pub fn dismiss(&mut self, key: &str) -> bool {
        let before = self.entries.len();
        self.entries
            .retain(|entry| entry.key.as_deref() != Some(key));
        self.entries.len() != before
    }

    /// Removes every queued notification.
    pub fn clear(&mut self) {
        self.entries.clear();
    }

    /// Reserves room for additional entries.
    pub fn reserve(&mut self, capacity: usize) {
        if capacity > self.entries.capacity() {
            self.entries.reserve(capacity - self.entries.capacity());
        }
    }

    fn prune(&mut self) {
        self.entries.retain(|entry| !entry.is_expired());
    }

    fn evict(&mut self) {
        let limit = self.max_queued.max(1);
        while self.entries.len() > limit {
            self.entries.remove(0);
        }
    }
}

/// Appends the notification overlay to a finished draw list. Commands are
/// inserted after z sorting, so cards paint above every laid-out root.
pub fn append_notification_commands(
    world: &World,
    measure: &mut dyn UiTextMeasure,
    draw: &mut UiDrawList,
) {
    let Some(notifications) = world.get_resource::<UiNotifications>() else {
        return;
    };
    let Some((entity, view)) = overlay_view(world) else {
        return;
    };
    let themes = world.get_resource::<UiThemes>();
    let theme = themes.as_deref().map(|themes| &themes.active);

    let margin = notifications.margin.max(0.0);
    let width = notifications
        .width
        .min((view.size.width - margin * 2.0).max(160.0))
        .max(160.0);
    let gap = notifications.gap.max(0.0);
    let max_height = (view.size.height - margin * 2.0).max(0.0);

    let header_base = UiTextStyle {
        size: 11.0,
        weight: 700,
        wrap: UiTextWrap::NoWrap,
        ..Default::default()
    };
    let title_base = UiTextStyle {
        size: 15.0,
        weight: 600,
        wrap: UiTextWrap::Word,
        ..Default::default()
    };
    let message_base = UiTextStyle {
        size: 13.0,
        wrap: UiTextWrap::Word,
        ..Default::default()
    };
    let header_style = resolve_text(theme, &header_base);
    let title_style = resolve_text(theme, &title_base);
    let message_style = resolve_text(theme, &message_base);
    let background = token_color(theme, "surface", [0.09, 0.10, 0.14, 1.0]);
    let border = token_color(theme, "border", [0.22, 0.25, 0.33, 1.0]);
    let shadow = theme
        .and_then(|theme| {
            theme
                .shadows
                .get("panel")
                .map(|shadow| theme.resolve_color(&shadow.color))
        })
        .unwrap_or([0.0, 0.0, 0.0, 0.28]);

    let pad = 12.0;
    let text_pad = 12.0;
    let text_width = (width - text_pad * 2.0).max(1.0);

    let (horizontal, vertical) = notifications.placement.anchors();
    let x = match horizontal {
        HorizontalAnchor::Left => view.offset.x + margin,
        HorizontalAnchor::Center => view.offset.x + ((view.size.width - width) * 0.5).max(0.0),
        HorizontalAnchor::Right => view.offset.x + (view.size.width - width - margin).max(0.0),
    };

    let mut cards = Vec::new();
    let mut total = 0.0;
    for notification in notifications.visible() {
        let mut label = notification.severity.label().to_string();
        if notification.repeat > 1 {
            label.push_str(&format!("  \u{00d7}{}", notification.repeat));
        }
        let label_height = measure
            .measure(&label, &header_base, Some(text_width))
            .height;
        let title_height = if notification.title.is_empty() {
            0.0
        } else {
            measure
                .measure(&notification.title, &title_base, Some(text_width))
                .height
        };
        let message_height = if notification.message.is_empty() {
            0.0
        } else {
            measure
                .measure(&notification.message, &message_base, Some(text_width))
                .height
        };
        let mut text_height = title_height;
        if message_height > 0.0 {
            if text_height > 0.0 {
                text_height += 4.0;
            }
            text_height += message_height;
        }
        let height = HEADER_HEIGHT + 10.0 + text_height + pad;
        if total + height > max_height && !cards.is_empty() {
            break;
        }
        cards.push((
            notification,
            label,
            label_height,
            title_height,
            message_height,
            height,
        ));
        total += height + gap;
    }
    if total > 0.0 {
        total -= gap;
    }

    // Bottom-anchored stacks put the newest card closest to the edge.
    if vertical == VerticalAnchor::Bottom {
        cards.reverse();
    }
    let mut y = match vertical {
        VerticalAnchor::Top => view.offset.y + margin,
        VerticalAnchor::Center => view.offset.y + ((view.size.height - total) * 0.5).max(0.0),
        VerticalAnchor::Bottom => view.offset.y + (view.size.height - margin - total).max(0.0),
    };

    for (notification, label, label_height, title_height, message_height, height) in cards {
        let age = notification.visible_time as f32;
        let progress = if age <= 0.0 {
            1.0
        } else {
            (age / FADE_SECONDS).clamp(0.0, 1.0)
        };
        let eased = 1.0 - (1.0 - progress).powi(3);
        let mut alpha = eased;
        if notification.duration > 0.0 {
            let remaining = notification.duration - age;
            if remaining < FADE_OUT_SECONDS {
                alpha *= (remaining / FADE_OUT_SECONDS).clamp(0.0, 1.0);
            }
        }
        let slide = 1.0 - eased;
        let slide_x = match horizontal {
            HorizontalAnchor::Left => -SLIDE_DISTANCE * slide,
            HorizontalAnchor::Right => SLIDE_DISTANCE * slide,
            HorizontalAnchor::Center => 0.0,
        };
        let slide_y = match vertical {
            VerticalAnchor::Top => -SLIDE_DISTANCE * 0.6 * slide,
            VerticalAnchor::Bottom => SLIDE_DISTANCE * 0.6 * slide,
            VerticalAnchor::Center => 0.0,
        };

        let rect = UiRect::new(x + slide_x, y + slide_y, width, height);
        let color = token_color(
            theme,
            notification.severity.token(),
            notification.severity.fallback(),
        );
        let header_text = contrasting_text(color);
        draw.commands.push(UiDrawCommand::Shadow {
            entity,
            rect,
            color: with_alpha(shadow, alpha),
            offset: UiPoint::new(0.0, 4.0),
            blur: 12.0,
            spread: 0.0,
            radius: [8.0; 4],
            clip: None,
        });
        draw.commands.push(UiDrawCommand::Rect {
            entity,
            rect,
            color: with_alpha(background, alpha),
            radius: [8.0; 4],
            clip: None,
        });
        draw.commands.push(UiDrawCommand::Rect {
            entity,
            rect: UiRect::new(rect.x, rect.y, rect.width, HEADER_HEIGHT),
            color: with_alpha(color, alpha),
            radius: [8.0, 8.0, 0.0, 0.0],
            clip: None,
        });
        draw.commands.push(UiDrawCommand::Border {
            entity,
            rect,
            width: 1.0,
            color: with_alpha(border, alpha),
            radius: [8.0; 4],
            clip: None,
        });

        let label_y = rect.y + (HEADER_HEIGHT - label_height) * 0.5;
        draw.commands.push(UiDrawCommand::Text {
            entity,
            rect: UiRect::new(rect.x + text_pad, label_y, text_width, label_height),
            text: label,
            style: {
                let mut style = header_style.clone();
                style.color = with_alpha(header_text, alpha);
                style
            },
            clip: None,
            caret: None,
            selection: None,
        });

        let text_x = rect.x + text_pad;
        let mut text_y = rect.y + HEADER_HEIGHT + 10.0;
        if title_height > 0.0 {
            draw.commands.push(UiDrawCommand::Text {
                entity,
                rect: UiRect::new(text_x, text_y, text_width, title_height),
                text: notification.title.clone(),
                style: {
                    let mut style = title_style.clone();
                    style.color = with_alpha(style.color, alpha);
                    style
                },
                clip: None,
                caret: None,
                selection: None,
            });
            text_y += title_height;
        }
        if message_height > 0.0 {
            if title_height > 0.0 {
                text_y += 4.0;
            }
            draw.commands.push(UiDrawCommand::Text {
                entity,
                rect: UiRect::new(text_x, text_y, text_width, message_height),
                text: notification.message.clone(),
                style: {
                    let mut style = message_style.clone();
                    style.color = with_alpha(style.color, alpha);
                    style
                },
                clip: None,
                caret: None,
                selection: None,
            });
        }

        y += height + gap;
    }
}

fn with_alpha(mut color: UiRgba, alpha: f32) -> UiRgba {
    color[3] *= alpha.clamp(0.0, 1.0);
    color
}

/// Picks near-black or white for text on a colored header bar.
fn contrasting_text(background: UiRgba) -> UiRgba {
    fn linear(channel: f32) -> f32 {
        if channel <= 0.04045 {
            channel / 12.92
        } else {
            ((channel + 0.055) / 1.055).powf(2.4)
        }
    }
    let luminance = 0.2126 * linear(background[0])
        + 0.7152 * linear(background[1])
        + 0.0722 * linear(background[2]);
    if luminance > 0.45 {
        [0.04, 0.05, 0.07, 1.0]
    } else {
        [1.0, 1.0, 1.0, 1.0]
    }
}

fn resolve_text(theme: Option<&UiTheme>, style: &UiTextStyle) -> UiResolvedTextStyle {
    match theme {
        Some(theme) => theme.resolve_text(style),
        None => {
            let mut style = style.clone();
            style.color = crate::style::UiColor::rgba([0.92, 0.94, 1.0, 1.0]);
            UiResolvedTextStyle::from(&style)
        }
    }
}

fn token_color(theme: Option<&UiTheme>, name: &str, fallback: UiRgba) -> UiRgba {
    theme
        .and_then(|themes| themes.color(name))
        .unwrap_or(fallback)
}

/// Primary visible root, used as the screen-space anchor.
///
/// The runtime resizes every root view to the window size, so area and order
/// cannot tell a full-viewport root from an offset overlay root. Prefer the
/// first visible root without an offset and fall back to the first visible
/// root when every root is offset.
fn overlay_view(world: &World) -> Option<(Entity, UiView)> {
    let forest = world.get_resource::<UiForest>()?;
    let views = world.get_component_store::<UiView>()?;
    let mut fallback = None;
    for root in forest.roots() {
        let Some(view) = views.get_component(root.index).copied() else {
            continue;
        };
        if !view.visible {
            continue;
        }
        fallback.get_or_insert((*root, view));
        if view.offset == UiPoint::ZERO {
            return Some((*root, view));
        }
    }
    fallback
}
