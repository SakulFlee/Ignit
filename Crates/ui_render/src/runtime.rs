//! Generic window-event conversion and the UI update system.

use std::sync::{Arc, Mutex};

use ignit_app::{Module, UiSystem};
use ignit_ecs::{System, World};
use ignit_ecs_bridge::{
    CursorIcon, DeltaTime, DeviceResource, InputCapture, QueueResource, ScenePresentation,
    ScenePresentationMode, SceneViewport, SurfaceFormatResource, WindowEvent, WindowEventQueue,
    WindowScaleFactor, WindowSize,
};
use ignit_ui::{
    UiDockState, UiInputCapture, UiInputState, UiKey, UiModifiers, UiNotifications, UiPoint,
    UiTextStats, UiView, UiViewportRect,
};
use ignit_ui_text::TextEngine;
use wgpu::{Device, Queue, TextureFormat};
use winit::event::{ElementState, MouseScrollDelta, TouchPhase};
use winit::keyboard::{Key, KeyCode, NamedKey, PhysicalKey};

use crate::UiLayerRenderer;

/// Shared text engine resource inserted into the ECS by [`UiRenderModule`].
///
/// The UI update system and the [`UiLayerRenderer`] both use this same engine,
/// so shaped text and uploaded glyph atlas pages stay in sync. Other modules,
/// such as debug panels, can read this resource to measure or shape text with
/// the same fonts and cache.
#[derive(Clone)]
pub struct UiTextResource(
    /// The shared text engine behind a mutex.
    pub Arc<Mutex<TextEngine>>,
);

/// Tracks whether a dead-key accent is armed by the quick-menu toggle key.
///
/// On layouts where the physical Backquote key is a dead accent (for example
/// German `^`), winit composes the next character into an accented glyph.
/// Normalizing that first character to its base letter keeps search input
/// predictable while retaining the layout-independent physical key binding.
#[derive(Debug, Default)]
struct DeadKeyPending(bool);

/// Adds the UI layer renderer and the pre-game UI update phase.
pub struct UiRenderModule {
    text: Arc<Mutex<TextEngine>>,
    format: Option<TextureFormat>,
}

impl UiRenderModule {
    /// Creates the module with a shared text engine.
    ///
    /// The same engine is inserted as [`UiTextResource`] during module setup,
    /// handed to the UI update system, and used by the layer renderer for text
    /// shaping and glyph atlas uploads.
    ///
    /// ```
    /// use std::sync::{Arc, Mutex};
    /// use ignit_ui_render::UiRenderModule;
    /// use ignit_ui_text::TextEngine;
    ///
    /// let text = Arc::new(Mutex::new(TextEngine::new()));
    /// let module = UiRenderModule::new(text);
    /// ```
    pub fn new(text: Arc<Mutex<TextEngine>>) -> Self {
        Self { text, format: None }
    }

    /// Overrides the color target format used by the UI layer renderer.
    ///
    /// When unset, overlay registration uses the `SurfaceFormatResource`
    /// inserted by the engine, falling back to
    /// [`TextureFormat::Bgra8UnormSrgb`].
    ///
    /// ```
    /// use std::sync::{Arc, Mutex};
    /// use ignit_ui_render::UiRenderModule;
    /// use ignit_ui_text::TextEngine;
    /// use wgpu::TextureFormat;
    ///
    /// let text = Arc::new(Mutex::new(TextEngine::new()));
    /// let module = UiRenderModule::new(text).with_format(TextureFormat::Rgba8UnormSrgb);
    /// ```
    pub fn with_format(mut self, format: TextureFormat) -> Self {
        self.format = Some(format);
        self
    }
}

impl Module for UiRenderModule {
    fn setup(&self, ecs: &mut World, _device: &Device, _queue: &Queue) -> Vec<Box<dyn System>> {
        ignit_ui::init(ecs);
        ecs.insert_resource(ignit_ui::UiClipboardResource::new(
            ignit_ui_text::SystemClipboard::new(),
        ));
        ecs.insert_resource(UiTextResource(Arc::clone(&self.text)));
        if ecs.get_resource::<InputCapture>().is_none() {
            ecs.insert_resource(InputCapture::default());
        }
        crate::quick_menu::init(ecs);
        if ecs.get_resource::<DeadKeyPending>().is_none() {
            ecs.insert_resource(DeadKeyPending::default());
        }
        Vec::new()
    }

    fn register_overlays(
        &self,
        ecs: &mut World,
        layer_renderers: &mut Vec<Box<dyn ignit_app::LayerRenderer>>,
    ) {
        let Some(device) = ecs.get_resource::<DeviceResource>().map(|r| r.0.clone()) else {
            return;
        };
        let Some(queue) = ecs.get_resource::<QueueResource>().map(|r| r.0.clone()) else {
            return;
        };
        let format = self
            .format
            .or_else(|| ecs.get_resource::<SurfaceFormatResource>().map(|r| r.0))
            .unwrap_or(TextureFormat::Bgra8UnormSrgb);
        layer_renderers.push(Box::new(UiLayerRenderer::new(
            &device,
            &queue,
            format,
            Arc::clone(&self.text),
        )));
    }

    fn ui_systems(&self, _ecs: &mut World) -> Vec<Box<dyn UiSystem>> {
        vec![Box::new(UiUpdateSystem::new(Arc::clone(&self.text)))]
    }
}

pub(crate) struct UiUpdateSystem {
    text: Arc<Mutex<TextEngine>>,
    touch: Option<u64>,
}

impl UiUpdateSystem {
    pub(crate) fn new(text: Arc<Mutex<TextEngine>>) -> Self {
        Self { text, touch: None }
    }
}

impl UiSystem for UiUpdateSystem {
    fn name(&self) -> &str {
        "ignit-ui-update"
    }

    fn run(&mut self, world: &mut World) {
        apply_window_events(world, &mut self.touch);
        let mut input = world
            .get_resource::<UiInputState>()
            .map(|input| (*input).clone())
            .unwrap_or_default();
        let quick_menu_active = crate::quick_menu::update(world, &mut input);
        world.insert_resource(input);
        let delta = world
            .get_resource::<DeltaTime>()
            .map(|time| time.0)
            .unwrap_or(0.0);
        if let Some(mut notifications) = world.get_resource_mut::<UiNotifications>() {
            notifications.advance(delta);
        }
        let mut text = self.text.lock().expect("ui text mutex poisoned");
        text.set_scale(max_ui_scale(world));
        ignit_ui::update(world, &mut *text);
        if quick_menu_active && let Some(mut capture) = world.get_resource_mut::<UiInputCapture>() {
            capture.pointer = true;
            capture.wheel = true;
            capture.keyboard = true;
            capture.text = true;
            capture.gamepad = true;
            capture.modal = true;
        }
        ignit_ui::publish_floating_viewport(world);
        let stats = text.stats();
        world.insert_resource(UiTextStats {
            cache_hits: stats.cache_hits,
            cache_misses: stats.cache_misses,
            rasterizations: stats.rasterizations,
            atlas_hits: stats.atlas_hits,
            atlas_pages: stats.atlas_pages,
            evictions: stats.evictions,
        });
        publish_scene_viewport(world);
        publish_capture(world, self.touch);
    }
}

/// Forwards the dock viewport and active theme background to the engine.
///
/// The UI works in logical units; the renderer and camera aspect use physical
/// surface pixels.
fn publish_scene_viewport(world: &mut World) {
    let scale = world
        .get_resource::<WindowScaleFactor>()
        .map(|scale| scale.0 as f32)
        .unwrap_or(1.0)
        .max(0.01);
    let (physical_width, physical_height) = world
        .get_resource::<WindowSize>()
        .map(|size| (size.0.x as f32, size.0.y as f32))
        .unwrap_or((0.0, 0.0));
    let logical_width = physical_width / scale;
    let logical_height = physical_height / scale;

    let viewport = world
        .get_resource::<UiViewportRect>()
        .map(|viewport| *viewport)
        .unwrap_or_default();
    let background = world
        .get_resource::<ignit_ui::UiThemes>()
        .and_then(|themes| themes.active.color("bg"))
        .unwrap_or([0.045, 0.052, 0.075, 1.0]);

    if physical_width <= 0.0 || physical_height <= 0.0 {
        return;
    }

    let (hidden, texture) = {
        let dock = world.get_resource::<UiDockState>();
        let hidden = dock
            .as_ref()
            .is_some_and(|dock| dock.enabled && !dock.viewport_visible());
        let texture = dock.as_ref().is_some_and(|dock| {
            dock.enabled && dock.viewport_floating() && dock.viewport_visible()
        });
        (hidden, texture)
    };
    world.insert_resource(ScenePresentationMode(if texture {
        ScenePresentation::Texture
    } else {
        ScenePresentation::Surface
    }));

    if hidden {
        world.insert_resource(SceneViewport::hidden(background));
    } else if viewport.valid && !viewport.is_full(logical_width, logical_height) {
        let x = (viewport.x * scale).clamp(0.0, physical_width);
        let y = (viewport.y * scale).clamp(0.0, physical_height);
        let width = (viewport.width * scale).clamp(0.0, physical_width - x);
        let height = (viewport.height * scale).clamp(0.0, physical_height - y);
        world.insert_resource(SceneViewport {
            x,
            y,
            width,
            height,
            valid: width > 0.0 && height > 0.0,
            visible: true,
            background,
        });
    } else {
        world.insert_resource(SceneViewport::full(
            physical_width,
            physical_height,
            background,
        ));
    }
}

/// Largest logical-to-physical scale of any UI root.
///
/// Text is rasterized at this scale so window HiDPI scaling and editor canvas
/// zoom stay sharp instead of magnifying a 1x glyph atlas.
fn max_ui_scale(world: &World) -> f32 {
    world
        .get_component_store::<UiView>()
        .map(|views| {
            views
                .components
                .iter()
                .map(|view| view.scale)
                .fold(1.0, f32::max)
        })
        .unwrap_or(1.0)
}

fn apply_window_events(world: &mut World, touch: &mut Option<u64>) {
    let events = world
        .get_resource_mut::<WindowEventQueue>()
        .map(|mut queue| queue.drain())
        .unwrap_or_default();
    let mut scale = world
        .get_resource::<WindowScaleFactor>()
        .map(|scale| scale.0 as f32)
        .unwrap_or(1.0)
        .max(0.5);

    let mut resize = None;
    let mut scale_changed = false;
    let mut dead_key = world
        .get_resource::<DeadKeyPending>()
        .is_some_and(|state| state.0);
    let mut input = world
        .get_resource::<UiInputState>()
        .map(|input| (*input).clone())
        .unwrap_or_default();

    for event in events {
        match event {
            WindowEvent::CursorMoved { position } => {
                // UI layout and hit-testing use logical pixels; winit reports
                // cursor and touch coordinates in physical pixels.
                let next = UiPoint::new(position.x as f32 / scale, position.y as f32 / scale);
                input.pointer_delta.x += next.x - input.pointer.x;
                input.pointer_delta.y += next.y - input.pointer.y;
                input.pointer = next;
            }
            WindowEvent::MouseInput { state, button } => {
                let target = match button {
                    winit::event::MouseButton::Left => Some((
                        &mut input.primary_down,
                        &mut input.primary_pressed,
                        &mut input.primary_released,
                    )),
                    winit::event::MouseButton::Right => Some((
                        &mut input.secondary_down,
                        &mut input.secondary_pressed,
                        &mut input.secondary_released,
                    )),
                    winit::event::MouseButton::Middle => Some((
                        &mut input.middle_down,
                        &mut input.middle_pressed,
                        &mut input.middle_released,
                    )),
                    _ => None,
                };
                if let Some((down, pressed, released)) = target {
                    match state {
                        ElementState::Pressed => {
                            *down = true;
                            *pressed = true;
                        }
                        ElementState::Released => {
                            *down = false;
                            *released = true;
                        }
                    }
                }
            }
            WindowEvent::MouseWheel { delta } => {
                let (x, y) = match delta {
                    MouseScrollDelta::LineDelta(x, y) => (x * 40.0, -y * 40.0),
                    MouseScrollDelta::PixelDelta(position) => {
                        // Pixel deltas are physical pixels too; convert to UI
                        // logical units so scrolling speed matches the layout.
                        (position.x as f32 / scale, -(position.y as f32) / scale)
                    }
                };
                input.wheel.x += x;
                input.wheel.y += y;
            }
            WindowEvent::KeyboardInput { event, .. } => match event.state {
                ElementState::Pressed => {
                    if let Some(key) =
                        ui_key_press(&event.physical_key, &event.logical_key, &mut dead_key)
                    {
                        input.press_key(key);
                    }
                }
                ElementState::Released => {
                    if let Some(key) = ui_key_for(&event.physical_key, &event.logical_key) {
                        input.release_key(key);
                    }
                }
            },
            WindowEvent::ModifiersChanged(modifiers) => {
                input.modifiers = UiModifiers {
                    shift: modifiers.shift_key(),
                    ctrl: modifiers.control_key(),
                    alt: modifiers.alt_key(),
                    super_key: modifiers.super_key(),
                };
            }
            WindowEvent::Resized(size) => {
                resize = Some(size);
            }
            WindowEvent::ScaleFactorChanged(new_scale) => {
                scale = new_scale as f32;
                scale_changed = true;
                if let Some(mut factor) = world.get_resource_mut::<WindowScaleFactor>() {
                    factor.0 = new_scale;
                }
            }
            WindowEvent::Focused(focused) => {
                if !focused {
                    input.primary_down = false;
                    input.secondary_down = false;
                    input.middle_down = false;
                    input.keys_pressed.clear();
                    // A blurred window never delivers the matching releases.
                    input.keys_down.clear();
                    dead_key = false;
                }
            }
            WindowEvent::Touch(touch_event) => {
                input.pointer = UiPoint::new(
                    touch_event.location.x as f32 / scale,
                    touch_event.location.y as f32 / scale,
                );
                match touch_event.phase {
                    TouchPhase::Started => {
                        input.primary_down = true;
                        input.primary_pressed = true;
                        *touch = Some(touch_event.id);
                    }
                    TouchPhase::Moved => {
                        input.primary_down = true;
                    }
                    TouchPhase::Ended | TouchPhase::Cancelled => {
                        input.primary_down = false;
                        input.primary_released = true;
                        touch.take();
                    }
                }
            }
            WindowEvent::Ime(winit::event::Ime::Commit(text)) => {
                let text = if dead_key {
                    dead_key = false;
                    strip_dead_accent(&text)
                } else {
                    text
                };
                input.text.push_str(&text);
            }
            WindowEvent::Ime(_) => {}
        }
    }

    if let Some(mut state) = world.get_resource_mut::<DeadKeyPending>() {
        state.0 = dead_key;
    } else if dead_key {
        world.insert_resource(DeadKeyPending(true));
    }
    world.insert_resource(input);
    let physical_size = resize.or_else(|| {
        scale_changed.then(|| {
            world
                .get_resource::<WindowSize>()
                .map(|size| winit::dpi::PhysicalSize::new(size.0.x, size.0.y))
                .unwrap_or(winit::dpi::PhysicalSize::new(0, 0))
        })
    });
    if let Some(size) = physical_size.filter(|size| size.width > 0 && size.height > 0) {
        let logical = (size.width as f32 / scale, size.height as f32 / scale);
        let roots = world
            .get_resource::<ignit_ui::UiForest>()
            .map(|forest| forest.roots().to_vec())
            .unwrap_or_default();
        if let Some(views) = world.get_component_store_mut::<UiView>() {
            let store = views.get_mut_store();
            for root in roots {
                if let Some(view) = store.get_component_mut(root.index) {
                    view.size = ignit_ui::UiSize::new(logical.0, logical.1);
                    view.scale = scale;
                }
            }
        }
    }
}

fn publish_capture(world: &mut World, touch: Option<u64>) {
    let ui_capture = world
        .get_resource::<UiInputCapture>()
        .map(|capture| (*capture).clone())
        .unwrap_or_default();
    let input = world
        .get_resource::<UiInputState>()
        .map(|input| (*input).clone())
        .unwrap_or_default();
    let Some(mut capture) = world.get_resource_mut::<InputCapture>() else {
        return;
    };
    capture.pointer |= ui_capture.pointer;
    capture.wheel |= ui_capture.wheel;
    capture.keyboard |= ui_capture.keyboard;
    capture.text |= ui_capture.text;
    capture.gamepad |= ui_capture.gamepad;
    capture.modal |= ui_capture.modal;
    capture.cursor = ui_capture.cursor.map(engine_cursor);
    if let Some(id) = touch
        && ui_capture.pointer
    {
        capture.captured_touches.insert(id);
    }
    if input.primary_down && capture.pointer {
        capture.mouse_drag = true;
    }
}

fn engine_cursor(cursor: ignit_ui::UiCursorIcon) -> CursorIcon {
    match cursor {
        ignit_ui::UiCursorIcon::Default => CursorIcon::Default,
        ignit_ui::UiCursorIcon::Pointer => CursorIcon::Pointer,
        ignit_ui::UiCursorIcon::Text => CursorIcon::Text,
        ignit_ui::UiCursorIcon::ResizeHorizontal => CursorIcon::ResizeHorizontal,
        ignit_ui::UiCursorIcon::ResizeVertical => CursorIcon::ResizeVertical,
        ignit_ui::UiCursorIcon::ResizeNorth => CursorIcon::ResizeNorth,
        ignit_ui::UiCursorIcon::ResizeSouth => CursorIcon::ResizeSouth,
        ignit_ui::UiCursorIcon::ResizeEast => CursorIcon::ResizeEast,
        ignit_ui::UiCursorIcon::ResizeWest => CursorIcon::ResizeWest,
        ignit_ui::UiCursorIcon::ResizeNwSe => CursorIcon::ResizeNwSe,
        ignit_ui::UiCursorIcon::ResizeNeSw => CursorIcon::ResizeNeSw,
        ignit_ui::UiCursorIcon::Grab => CursorIcon::Grab,
        ignit_ui::UiCursorIcon::Grabbing => CursorIcon::Grabbing,
    }
}

fn is_modifier_key(key: &Key) -> bool {
    matches!(
        key,
        Key::Named(
            NamedKey::Shift
                | NamedKey::Control
                | NamedKey::Alt
                | NamedKey::AltGraph
                | NamedKey::Super
                | NamedKey::Meta
                | NamedKey::Hyper
                | NamedKey::CapsLock
                | NamedKey::NumLock
                | NamedKey::ScrollLock
                | NamedKey::Fn
                | NamedKey::FnLock
                | NamedKey::Symbol
                | NamedKey::SymbolLock
        )
    )
}

fn ui_key_press(physical: &PhysicalKey, logical: &Key, dead_key: &mut bool) -> Option<UiKey> {
    if matches!(physical, PhysicalKey::Code(KeyCode::Backquote)) {
        *dead_key = true;
        return Some(UiKey::Backquote);
    }
    if *dead_key {
        if matches!(logical, Key::Dead(_)) {
            return None;
        }
        if is_modifier_key(logical) {
            return ui_key(logical);
        }
        if matches!(physical, PhysicalKey::Code(KeyCode::Space)) {
            *dead_key = false;
            return Some(UiKey::Space);
        }
        *dead_key = false;
        if let Key::Character(text) = logical {
            let normalized = strip_dead_accent(text);
            return normalized.chars().next().map(UiKey::Character);
        }
    }
    ui_key_for(physical, logical)
}

/// Removes a dead-key accent from the first character of `text`.
fn strip_dead_accent(text: &str) -> String {
    let mut chars = text.chars();
    let Some(first) = chars.next() else {
        return String::new();
    };
    let lower = first.to_lowercase().next().unwrap_or(first);
    let base = match lower {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' | 'ă' | 'ą' => 'a',
        'ç' | 'ć' | 'ĉ' | 'ċ' | 'č' => 'c',
        'ď' | 'đ' => 'd',
        'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ĕ' | 'ė' | 'ę' | 'ě' => 'e',
        'ĝ' | 'ğ' | 'ġ' | 'ģ' => 'g',
        'ĥ' | 'ħ' => 'h',
        'ì' | 'í' | 'î' | 'ï' | 'ĩ' | 'ī' | 'ĭ' | 'į' | 'ı' => 'i',
        'ĵ' => 'j',
        'ķ' => 'k',
        'ĺ' | 'ļ' | 'ľ' | 'ŀ' | 'ł' => 'l',
        'ñ' | 'ń' | 'ņ' | 'ň' => 'n',
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' | 'ŏ' | 'ő' => 'o',
        'ŕ' | 'ŗ' | 'ř' => 'r',
        'ś' | 'ŝ' | 'ş' | 'š' => 's',
        'ţ' | 'ť' | 'ŧ' => 't',
        'ù' | 'ú' | 'û' | 'ü' | 'ũ' | 'ū' | 'ŭ' | 'ů' | 'ű' | 'ų' => 'u',
        'ŵ' => 'w',
        'ý' | 'ÿ' | 'ŷ' => 'y',
        'ź' | 'ż' | 'ž' => 'z',
        _ => first,
    };
    let base = if first != lower && base.is_ascii_lowercase() {
        base.to_ascii_uppercase()
    } else {
        base
    };
    let mut out = String::with_capacity(text.len());
    out.push(base);
    for ch in chars {
        if !('\u{0300}'..='\u{036f}').contains(&ch) {
            out.push(ch);
        }
    }
    out
}

fn ui_key_for(physical: &PhysicalKey, logical: &Key) -> Option<UiKey> {
    if matches!(physical, PhysicalKey::Code(KeyCode::Backquote)) {
        Some(UiKey::Backquote)
    } else {
        ui_key(logical)
    }
}

fn ui_key(key: &Key) -> Option<UiKey> {
    match key {
        Key::Named(NamedKey::Tab) => Some(UiKey::Tab),
        Key::Named(NamedKey::Enter) => Some(UiKey::Enter),
        Key::Named(NamedKey::Escape) => Some(UiKey::Escape),
        Key::Named(NamedKey::Backspace) => Some(UiKey::Backspace),
        Key::Named(NamedKey::Delete) => Some(UiKey::Delete),
        Key::Named(NamedKey::ArrowLeft) => Some(UiKey::ArrowLeft),
        Key::Named(NamedKey::ArrowRight) => Some(UiKey::ArrowRight),
        Key::Named(NamedKey::ArrowUp) => Some(UiKey::ArrowUp),
        Key::Named(NamedKey::ArrowDown) => Some(UiKey::ArrowDown),
        Key::Named(NamedKey::Home) => Some(UiKey::Home),
        Key::Named(NamedKey::End) => Some(UiKey::End),
        Key::Named(NamedKey::PageUp) => Some(UiKey::PageUp),
        Key::Named(NamedKey::PageDown) => Some(UiKey::PageDown),
        Key::Named(NamedKey::F1) => Some(UiKey::Function(1)),
        Key::Named(NamedKey::F2) => Some(UiKey::Function(2)),
        Key::Named(NamedKey::F3) => Some(UiKey::Function(3)),
        Key::Named(NamedKey::F4) => Some(UiKey::Function(4)),
        Key::Named(NamedKey::F5) => Some(UiKey::Function(5)),
        Key::Named(NamedKey::F6) => Some(UiKey::Function(6)),
        Key::Named(NamedKey::F7) => Some(UiKey::Function(7)),
        Key::Named(NamedKey::F8) => Some(UiKey::Function(8)),
        Key::Named(NamedKey::F9) => Some(UiKey::Function(9)),
        Key::Named(NamedKey::F10) => Some(UiKey::Function(10)),
        Key::Named(NamedKey::F11) => Some(UiKey::Function(11)),
        Key::Named(NamedKey::F12) => Some(UiKey::Function(12)),
        Key::Named(NamedKey::Space) => Some(UiKey::Space),
        Key::Character(text) => text.chars().next().map(UiKey::Character),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ignit_ecs_bridge::{CursorIcon, WindowEvent};
    use ignit_ui::{UiBuilder, UiDocumentNode, UiLayout};

    #[test]
    fn window_events_update_pointer_and_buttons() {
        let mut world = World::new();
        ignit_ui::init(&mut world);
        world.insert_resource(WindowEventQueue::default());
        world.insert_resource(WindowScaleFactor(1.0));
        world.insert_resource(InputCapture::default());
        if let Some(mut queue) = world.get_resource_mut::<WindowEventQueue>() {
            queue.push(WindowEvent::CursorMoved {
                position: winit::dpi::PhysicalPosition::new(120.0, 80.0),
            });
            queue.push(WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: winit::event::MouseButton::Left,
            });
            queue.push(WindowEvent::MouseWheel {
                delta: MouseScrollDelta::LineDelta(0.0, 1.0),
            });
        }
        let mut touch = None;
        apply_window_events(&mut world, &mut touch);
        let input = world.get_resource::<UiInputState>().unwrap();
        assert_eq!(input.pointer, UiPoint::new(120.0, 80.0));
        assert!(input.primary_down);
        assert!(input.primary_pressed);
        assert_eq!(input.wheel.y, -40.0);
    }

    #[test]
    fn pointer_touch_and_wheel_convert_from_physical_to_logical() {
        let mut world = World::new();
        ignit_ui::init(&mut world);
        world.insert_resource(WindowEventQueue::default());
        world.insert_resource(WindowScaleFactor(1.5));
        world.insert_resource(InputCapture::default());
        if let Some(mut queue) = world.get_resource_mut::<WindowEventQueue>() {
            queue.push(WindowEvent::CursorMoved {
                position: winit::dpi::PhysicalPosition::new(240.0, 120.0),
            });
            queue.push(WindowEvent::MouseWheel {
                delta: MouseScrollDelta::PixelDelta(winit::dpi::PhysicalPosition::new(30.0, -15.0)),
            });
        }
        let mut touch = None;
        apply_window_events(&mut world, &mut touch);
        {
            let input = world.get_resource::<UiInputState>().unwrap();
            assert_eq!(input.pointer, UiPoint::new(160.0, 80.0));
            assert_eq!(input.pointer_delta, UiPoint::new(160.0, 80.0));
            assert_eq!(input.wheel, UiPoint::new(20.0, 10.0));
        }

        if let Some(mut queue) = world.get_resource_mut::<WindowEventQueue>() {
            queue.push(WindowEvent::Touch(winit::event::Touch {
                device_id: winit::event::DeviceId::dummy(),
                phase: TouchPhase::Started,
                location: winit::dpi::PhysicalPosition::new(150.0, 300.0),
                force: None,
                id: 7,
            }));
        }
        apply_window_events(&mut world, &mut touch);
        let input = world.get_resource::<UiInputState>().unwrap();
        assert_eq!(input.pointer, UiPoint::new(100.0, 200.0));
        assert!(input.primary_down);
        assert_eq!(touch, Some(7));
    }

    #[test]
    fn scale_factor_change_updates_root_view_without_resize() {
        let mut world = World::new();
        ignit_ui::init(&mut world);
        world.insert_resource(WindowEventQueue::default());
        world.insert_resource(WindowScaleFactor(1.0));
        world.insert_resource(WindowSize(cgmath::Vector2::new(1920, 1080)));
        world.insert_resource(InputCapture::default());
        let mut root =
            UiDocumentNode::new("scaled_root").layout(UiLayout::column().size(1920.0, 1080.0));
        root.view = Some(UiView::new(1920.0, 1080.0));
        let root_handle = UiBuilder::new()
            .root(root)
            .build(&mut world)
            .unwrap()
            .into_iter()
            .next()
            .unwrap();
        if let Some(mut queue) = world.get_resource_mut::<WindowEventQueue>() {
            queue.push(WindowEvent::ScaleFactorChanged(1.5));
        }
        let mut touch = None;
        apply_window_events(&mut world, &mut touch);
        let view = world
            .get_component_store::<UiView>()
            .unwrap()
            .get_component(root_handle.entity.index)
            .copied()
            .unwrap();
        assert_eq!(view.scale, 1.5);
        assert_eq!(view.size, ignit_ui::UiSize::new(1280.0, 720.0));
    }

    #[test]
    fn middle_mouse_button_updates_its_own_edges() {
        let mut world = World::new();
        ignit_ui::init(&mut world);
        world.insert_resource(WindowEventQueue::default());
        world.insert_resource(WindowScaleFactor(1.0));
        world.insert_resource(InputCapture::default());
        if let Some(mut queue) = world.get_resource_mut::<WindowEventQueue>() {
            queue.push(WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: winit::event::MouseButton::Middle,
            });
        }
        let mut touch = None;
        apply_window_events(&mut world, &mut touch);
        {
            let input = world.get_resource::<UiInputState>().unwrap();
            assert!(input.middle_down);
            assert!(input.middle_pressed);
            assert!(!input.middle_released);
            assert!(!input.primary_down);
            assert!(!input.secondary_down);
        }

        world
            .get_resource_mut::<UiInputState>()
            .unwrap()
            .end_frame();
        if let Some(mut queue) = world.get_resource_mut::<WindowEventQueue>() {
            queue.push(WindowEvent::MouseInput {
                state: ElementState::Released,
                button: winit::event::MouseButton::Middle,
            });
        }
        apply_window_events(&mut world, &mut touch);
        let input = world.get_resource::<UiInputState>().unwrap();
        assert!(!input.middle_down);
        assert!(input.middle_released);
        assert!(!input.middle_pressed);
    }

    #[test]
    fn backquote_uses_the_physical_key() {
        let key = ui_key_for(
            &PhysicalKey::Code(KeyCode::Backquote),
            &Key::Character("^".into()),
        );
        assert_eq!(key, Some(UiKey::Backquote));
        let key = ui_key_for(
            &PhysicalKey::Code(KeyCode::KeyA),
            &Key::Character("a".into()),
        );
        assert_eq!(key, Some(UiKey::Character('a')));
    }

    #[test]
    fn cursor_movement_accumulates_and_resets_pointer_delta() {
        let mut world = World::new();
        ignit_ui::init(&mut world);
        world.insert_resource(WindowEventQueue::default());
        world.insert_resource(WindowScaleFactor(1.0));
        world.insert_resource(InputCapture::default());
        world.insert_resource(UiInputState {
            pointer: UiPoint::new(10.0, 10.0),
            ..Default::default()
        });

        if let Some(mut queue) = world.get_resource_mut::<WindowEventQueue>() {
            queue.push(WindowEvent::CursorMoved {
                position: winit::dpi::PhysicalPosition::new(20.0, 15.0),
            });
            queue.push(WindowEvent::CursorMoved {
                position: winit::dpi::PhysicalPosition::new(25.0, 25.0),
            });
        }
        let mut touch = None;
        apply_window_events(&mut world, &mut touch);
        {
            let input = world.get_resource::<UiInputState>().unwrap();
            assert_eq!(input.pointer, UiPoint::new(25.0, 25.0));
            assert_eq!(input.pointer_delta, UiPoint::new(15.0, 15.0));
        }

        world
            .get_resource_mut::<UiInputState>()
            .unwrap()
            .end_frame();
        if let Some(mut queue) = world.get_resource_mut::<WindowEventQueue>() {
            queue.push(WindowEvent::CursorMoved {
                position: winit::dpi::PhysicalPosition::new(30.0, 25.0),
            });
        }
        apply_window_events(&mut world, &mut touch);
        let input = world.get_resource::<UiInputState>().unwrap();
        assert_eq!(input.pointer_delta, UiPoint::new(5.0, 0.0));
    }

    #[test]
    fn losing_focus_clears_held_keys() {
        let mut world = World::new();
        ignit_ui::init(&mut world);
        world.insert_resource(WindowEventQueue::default());
        world.insert_resource(WindowScaleFactor(1.0));
        world.insert_resource(InputCapture::default());
        world.insert_resource(UiInputState {
            keys_down: vec![UiKey::Character('w'), UiKey::Character('d')],
            ..Default::default()
        });
        if let Some(mut queue) = world.get_resource_mut::<WindowEventQueue>() {
            queue.push(WindowEvent::Focused(false));
        }
        let mut touch = None;
        apply_window_events(&mut world, &mut touch);
        let input = world.get_resource::<UiInputState>().unwrap();
        assert!(input.keys_down.is_empty());
    }

    #[test]
    fn dock_viewport_publishes_physical_scene_bounds() {
        let mut world = World::new();
        ignit_ui::init(&mut world);
        world.insert_resource(WindowSize(cgmath::Vector2::new(1600, 900)));
        world.insert_resource(WindowScaleFactor(2.0));
        world.insert_resource(ignit_ui::UiViewportRect {
            x: 100.0,
            y: 50.0,
            width: 600.0,
            height: 300.0,
            valid: true,
        });
        publish_scene_viewport(&mut world);
        let viewport = *world.get_resource::<SceneViewport>().unwrap();
        assert!(viewport.valid);
        assert_eq!(viewport.x, 200.0);
        assert_eq!(viewport.y, 100.0);
        assert_eq!(viewport.width, 1200.0);
        assert_eq!(viewport.height, 600.0);
    }

    #[test]
    fn a_full_viewport_uses_the_fast_path() {
        let mut world = World::new();
        ignit_ui::init(&mut world);
        world.insert_resource(WindowSize(cgmath::Vector2::new(1600, 900)));
        world.insert_resource(WindowScaleFactor(2.0));
        world.insert_resource(ignit_ui::UiViewportRect {
            x: 0.0,
            y: 0.0,
            width: 800.0,
            height: 450.0,
            valid: true,
        });
        publish_scene_viewport(&mut world);
        let viewport = *world.get_resource::<SceneViewport>().unwrap();
        assert!(viewport.is_full(1600.0, 900.0));
    }

    #[test]
    fn inactive_viewport_hides_the_scene() {
        let mut world = World::new();
        ignit_ui::init(&mut world);
        world.insert_resource(WindowSize(cgmath::Vector2::new(1600, 900)));
        world.insert_resource(WindowScaleFactor(1.0));
        let mut dock = UiDockState::default();
        dock.enabled = true;
        dock.layout = ignit_ui::UiDockLayout::new(ignit_ui::UiDockNode::tabs(["outliner"]));
        dock.layout.viewport_mode = ignit_ui::UiViewportMode::Closed;
        world.insert_resource(dock);
        world.insert_resource(UiViewportRect::default());

        publish_scene_viewport(&mut world);

        let viewport = *world.get_resource::<SceneViewport>().unwrap();
        assert!(!viewport.visible);
    }

    #[test]
    fn a_floating_viewport_requests_the_offscreen_target() {
        let mut world = World::new();
        ignit_ui::init(&mut world);
        world.insert_resource(WindowSize(cgmath::Vector2::new(1600, 900)));
        world.insert_resource(WindowScaleFactor(1.0));
        let mut dock = UiDockState::default();
        dock.enabled = true;
        dock.layout.viewport_mode = ignit_ui::UiViewportMode::Floating {
            rect: ignit_ui::UiRect::new(100.0, 50.0, 600.0, 300.0),
        };
        world.insert_resource(dock);
        world.insert_resource(UiViewportRect {
            x: 100.0,
            y: 50.0,
            width: 600.0,
            height: 300.0,
            valid: true,
        });

        publish_scene_viewport(&mut world);

        let viewport = *world.get_resource::<SceneViewport>().unwrap();
        assert!(viewport.visible);
        let mode = *world.get_resource::<ScenePresentationMode>().unwrap();
        assert!(mode.is_texture());
    }

    #[test]
    fn max_ui_scale_uses_the_largest_root_scale() {
        let mut world = World::new();
        ignit_ui::init(&mut world);
        for scale in [1.0, 2.5, 0.5] {
            let entity = world.spawn_entity();
            world
                .attach_component(
                    &entity,
                    UiView {
                        scale,
                        ..UiView::new(800.0, 600.0)
                    },
                )
                .unwrap();
        }
        assert_eq!(max_ui_scale(&world), 2.5);
    }

    #[test]
    fn ui_capture_maps_to_generic_capture() {
        let mut world = World::new();
        ignit_ui::init(&mut world);
        world.insert_resource(InputCapture::default());
        if let Some(mut capture) = world.get_resource_mut::<UiInputCapture>() {
            capture.pointer = true;
            capture.keyboard = true;
            capture.text = true;
            capture.gamepad = true;
            capture.modal = true;
            capture.cursor = Some(ignit_ui::UiCursorIcon::Text);
        }
        publish_capture(&mut world, Some(7));
        let capture = world.get_resource::<InputCapture>().unwrap();
        assert!(capture.pointer);
        assert!(capture.keyboard);
        assert!(capture.text);
        assert!(capture.gamepad);
        assert!(capture.modal);
        assert_eq!(capture.cursor, Some(CursorIcon::Text));
        assert!(capture.captures_touch(7));
    }

    #[test]
    fn dead_key_accent_is_stripped_after_backquote() {
        let mut dead = false;
        let backquote = ui_key_press(
            &PhysicalKey::Code(KeyCode::Backquote),
            &Key::Dead(Some('^')),
            &mut dead,
        );
        assert_eq!(backquote, Some(UiKey::Backquote));
        assert!(dead);

        let a = ui_key_press(
            &PhysicalKey::Code(KeyCode::KeyA),
            &Key::Character("â".into()),
            &mut dead,
        );
        assert_eq!(a, Some(UiKey::Character('a')));
        assert!(!dead);

        let mut dead = true;
        let uppercase = ui_key_press(
            &PhysicalKey::Code(KeyCode::KeyA),
            &Key::Character("Â".into()),
            &mut dead,
        );
        assert_eq!(uppercase, Some(UiKey::Character('A')));
        assert!(!dead);

        let mut dead = true;
        let space = ui_key_press(
            &PhysicalKey::Code(KeyCode::Space),
            &Key::Character("^".into()),
            &mut dead,
        );
        assert_eq!(space, Some(UiKey::Space));
        assert!(!dead);

        let mut dead = true;
        let plain = ui_key_press(
            &PhysicalKey::Code(KeyCode::KeyM),
            &Key::Character("m".into()),
            &mut dead,
        );
        assert_eq!(plain, Some(UiKey::Character('m')));
        assert!(!dead);
        assert_eq!(strip_dead_accent("école"), "ecole");
    }

    #[test]
    fn resize_cursors_map_to_the_engine() {
        use ignit_ui::UiCursorIcon;
        for (ui, engine) in [
            (UiCursorIcon::ResizeHorizontal, CursorIcon::ResizeHorizontal),
            (UiCursorIcon::ResizeVertical, CursorIcon::ResizeVertical),
            (UiCursorIcon::ResizeNorth, CursorIcon::ResizeNorth),
            (UiCursorIcon::ResizeSouth, CursorIcon::ResizeSouth),
            (UiCursorIcon::ResizeEast, CursorIcon::ResizeEast),
            (UiCursorIcon::ResizeWest, CursorIcon::ResizeWest),
            (UiCursorIcon::ResizeNwSe, CursorIcon::ResizeNwSe),
            (UiCursorIcon::ResizeNeSw, CursorIcon::ResizeNeSw),
        ] {
            assert_eq!(engine_cursor(ui), engine);
        }
    }
}

#[cfg(test)]
mod notification_tests {
    use super::*;
    use ignit_ui::{UiBuilder, UiDocumentNode, UiLayout, UiNotification, UiNotifications, UiView};

    struct DummySetting;

    impl ignit_ui::QuickSetting for DummySetting {
        fn id(&self) -> &'static str {
            "test.dummy"
        }
        fn section(&self) -> &'static str {
            "Test"
        }
        fn label(&self) -> &'static str {
            "Dummy"
        }
        fn value(&self, _world: &World) -> Option<ignit_ui::QuickSettingValue> {
            Some(ignit_ui::QuickSettingValue::Toggle(false))
        }
        fn apply(&self, _world: &mut World, _change: ignit_ui::QuickSettingChange) {}
    }

    #[test]
    fn ui_update_system_publishes_modal_capture_for_the_quick_menu() {
        let mut world = World::new();
        ignit_ui::init(&mut world);
        world.insert_resource(InputCapture::default());
        world.insert_resource(UiInputState::default());
        world.insert_resource(DeltaTime(0.016));
        {
            let mut registry = world
                .get_resource_mut::<ignit_ui::QuickMenuRegistry>()
                .unwrap();
            registry.register(Box::new(DummySetting));
        }
        let text = Arc::new(Mutex::new(TextEngine::new()));
        world.insert_resource(UiTextResource(Arc::clone(&text)));
        let mut system = UiUpdateSystem::new(text);

        world
            .get_resource_mut::<UiInputState>()
            .unwrap()
            .press_key(UiKey::Backquote);
        system.run(&mut world);
        assert!(
            world
                .get_resource::<ignit_ui::QuickMenuState>()
                .unwrap()
                .open
        );
        {
            let capture = world.get_resource::<InputCapture>().unwrap();
            assert!(capture.modal && capture.gamepad && capture.text);
        }
        assert!(
            world
                .get_resource::<UiInputState>()
                .unwrap()
                .keys_pressed
                .is_empty()
        );

        // Release and re-press Backquote to close; the closing frame still
        // captures input so the key cannot leak into gameplay.
        world.insert_resource(InputCapture::default());
        world
            .get_resource_mut::<UiInputState>()
            .unwrap()
            .release_key(UiKey::Backquote);
        system.run(&mut world);
        assert!(world.get_resource::<InputCapture>().unwrap().modal);

        world.insert_resource(InputCapture::default());
        world
            .get_resource_mut::<UiInputState>()
            .unwrap()
            .press_key(UiKey::Backquote);
        system.run(&mut world);
        assert!(
            !world
                .get_resource::<ignit_ui::QuickMenuState>()
                .unwrap()
                .open
        );
        assert!(world.get_resource::<InputCapture>().unwrap().modal);

        world.get_resource_mut::<InputCapture>().unwrap().clear();
        system.run(&mut world);
        assert!(!world.get_resource::<InputCapture>().unwrap().modal);
    }

    #[test]
    fn ui_update_system_paints_notifications() {
        let mut world = World::new();
        ignit_ui::init(&mut world);
        let mut root = UiDocumentNode::new("toast_root")
            .layout(UiLayout::column().size(800.0, 600.0))
            .child(UiDocumentNode::new("underlay").text("Underlay"));
        root.view = Some(UiView::new(800.0, 600.0));
        UiBuilder::new().root(root).build(&mut world).unwrap();

        let text = Arc::new(Mutex::new(TextEngine::new()));
        world.insert_resource(UiTextResource(Arc::clone(&text)));
        world.insert_resource(DeltaTime(0.016));
        let mut system = UiUpdateSystem::new(text);
        system.run(&mut world);

        world
            .get_resource_mut::<UiNotifications>()
            .unwrap()
            .post(UiNotification::info("Runtime toast", "Body").duration(6.0));
        system.run(&mut world);

        let draw = world.get_resource::<ignit_ui::UiDrawList>().unwrap();
        assert!(
            draw.commands
                .iter()
                .any(|command| matches!(command, ignit_ui::UiDrawCommand::Text { text, .. } if text == "Runtime toast")),
            "notification was not painted"
        );
    }
}
