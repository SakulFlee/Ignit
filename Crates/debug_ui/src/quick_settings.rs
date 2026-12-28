//! Quick-settings registrations for the debug overlays.

use ignit_audio::AudioDebugSettings;
use ignit_debug_render::{BoundsMode, DebugToggleState, TransformDebugSettings};
use ignit_ecs::World;
use ignit_physics::{PhysicsDebugSettings2D, PhysicsDebugSettings3D};
use ignit_ui::{
    QuickMenuRegistry, QuickSetting, QuickSettingChange, QuickSettingValue, UiDebugSettings,
};

struct ToggleSetting {
    id: &'static str,
    section: &'static str,
    label: &'static str,
    tags: &'static [&'static str],
    get: fn(&World) -> Option<bool>,
    set: fn(&mut World, bool),
}

impl QuickSetting for ToggleSetting {
    fn id(&self) -> &'static str {
        self.id
    }
    fn section(&self) -> &'static str {
        self.section
    }
    fn label(&self) -> &'static str {
        self.label
    }
    fn tags(&self) -> &'static [&'static str] {
        self.tags
    }
    fn value(&self, world: &World) -> Option<QuickSettingValue> {
        (self.get)(world).map(QuickSettingValue::Toggle)
    }
    fn apply(&self, world: &mut World, change: QuickSettingChange) {
        if matches!(change, QuickSettingChange::Activate)
            && let Some(value) = (self.get)(world)
        {
            (self.set)(world, !value);
        }
    }
}

struct ChoiceSetting {
    id: &'static str,
    section: &'static str,
    label: &'static str,
    tags: &'static [&'static str],
    labels: &'static [&'static str],
    get: fn(&World) -> Option<usize>,
    set: fn(&mut World, usize),
}

impl QuickSetting for ChoiceSetting {
    fn id(&self) -> &'static str {
        self.id
    }
    fn section(&self) -> &'static str {
        self.section
    }
    fn label(&self) -> &'static str {
        self.label
    }
    fn tags(&self) -> &'static [&'static str] {
        self.tags
    }
    fn value(&self, world: &World) -> Option<QuickSettingValue> {
        let selected = (self.get)(world)?;
        Some(QuickSettingValue::Choice {
            selected,
            labels: self.labels,
        })
    }
    fn apply(&self, world: &mut World, change: QuickSettingChange) {
        let Some(current) = (self.get)(world) else {
            return;
        };
        let len = self.labels.len() as i32;
        if len == 0 {
            return;
        }
        let next = match change {
            QuickSettingChange::Activate => (current as i32 + 1).rem_euclid(len) as usize,
            QuickSettingChange::Step(step) => (current as i32 + step).rem_euclid(len) as usize,
            QuickSettingChange::Set(index) => {
                if index >= self.labels.len() {
                    return;
                }
                index
            }
        };
        (self.set)(world, next);
    }
}

macro_rules! toggle {
    ($id:literal, $section:literal, $label:literal, $tags:expr, $get:expr, $set:expr) => {
        Box::new(ToggleSetting {
            id: $id,
            section: $section,
            label: $label,
            tags: $tags,
            get: $get,
            set: $set,
        }) as Box<dyn QuickSetting>
    };
}

macro_rules! choice {
    ($id:literal, $section:literal, $label:literal, $tags:expr, $labels:expr, $get:expr, $set:expr) => {
        Box::new(ChoiceSetting {
            id: $id,
            section: $section,
            label: $label,
            tags: $tags,
            labels: $labels,
            get: $get,
            set: $set,
        }) as Box<dyn QuickSetting>
    };
}

/// Registers all debug overlay settings on the generic quick-menu registry.
pub(crate) fn register(world: &mut World) {
    ignit_ui::init(world);
    let Some(mut registry) = world.get_resource_mut::<QuickMenuRegistry>() else {
        return;
    };
    let settings: Vec<Box<dyn QuickSetting>> = vec![
        // Debug render overlay.
        toggle!(
            "debug_render.enabled",
            "Debug render overlay",
            "Enable debug render overlay",
            &["debug", "render", "overlay", "viz", "enable", "master"],
            |world| world
                .get_resource::<DebugToggleState>()
                .map(|state| state.settings.enabled),
            |world, on| {
                if let Some(mut state) = world.get_resource_mut::<DebugToggleState>() {
                    state.settings.enabled = on;
                }
            }
        ),
        choice!(
            "debug_render.bounds",
            "Debug render overlay",
            "Model bounds",
            &[
                "bounds", "sphere", "spheres", "box", "boxes", "model", "both", "none", "off"
            ],
            &["Off", "Spheres", "Boxes", "Both"],
            |world| world.get_resource::<DebugToggleState>().map(|state| {
                match state.settings.bounds {
                    BoundsMode::Off => 0,
                    BoundsMode::Spheres => 1,
                    BoundsMode::Boxes => 2,
                    BoundsMode::Both => 3,
                }
            }),
            |world, selected| {
                if let Some(mut state) = world.get_resource_mut::<DebugToggleState>() {
                    state.settings.bounds = match selected {
                        0 => BoundsMode::Off,
                        1 => BoundsMode::Spheres,
                        2 => BoundsMode::Boxes,
                        _ => BoundsMode::Both,
                    };
                    if selected != 0 {
                        state.settings.enabled = true;
                    }
                }
            }
        ),
        toggle!(
            "debug_render.frustum",
            "Debug render overlay",
            "Camera / culling frustum",
            &["camera", "culling", "frustum", "frusta"],
            |world| world
                .get_resource::<DebugToggleState>()
                .map(|state| state.settings.frustum),
            |world, on| {
                if let Some(mut state) = world.get_resource_mut::<DebugToggleState>() {
                    state.settings.frustum = on;
                    if on {
                        state.settings.enabled = true;
                    }
                }
            }
        ),
        toggle!(
            "debug_render.lights",
            "Debug render overlay",
            "Light indicators",
            &["lights", "light", "indicators", "lighting"],
            |world| world
                .get_resource::<DebugToggleState>()
                .map(|state| state.settings.lights),
            |world, on| {
                if let Some(mut state) = world.get_resource_mut::<DebugToggleState>() {
                    state.settings.lights = on;
                    if on {
                        state.settings.enabled = true;
                    }
                }
            }
        ),
        toggle!(
            "debug_render.wireframe",
            "Debug render overlay",
            "Model wireframe",
            &["model", "wireframe", "wireframes", "mesh"],
            |world| world
                .get_resource::<DebugToggleState>()
                .map(|state| state.settings.wireframe),
            |world, on| {
                if let Some(mut state) = world.get_resource_mut::<DebugToggleState>() {
                    state.settings.wireframe = on;
                    if on {
                        state.settings.enabled = true;
                    }
                }
            }
        ),
        toggle!(
            "debug_render.grid_axes",
            "Debug render overlay",
            "World grid & axes",
            &["world", "grid", "axes", "axis", "ground"],
            |world| world
                .get_resource::<DebugToggleState>()
                .map(|state| state.settings.grid_axes),
            |world, on| {
                if let Some(mut state) = world.get_resource_mut::<DebugToggleState>() {
                    state.settings.grid_axes = on;
                    if on {
                        state.settings.enabled = true;
                    }
                }
            }
        ),
        toggle!(
            "debug_render.shadow_frusta",
            "Debug render overlay",
            "Shadow frusta",
            &["shadow", "frusta", "frustum", "shadows"],
            |world| world
                .get_resource::<DebugToggleState>()
                .map(|state| state.settings.shadow_frusta),
            |world, on| {
                if let Some(mut state) = world.get_resource_mut::<DebugToggleState>() {
                    state.settings.shadow_frusta = on;
                    if on {
                        state.settings.enabled = true;
                    }
                }
            }
        ),
        toggle!(
            "debug_render.selection",
            "Debug render overlay",
            "Selection highlight",
            &["selection", "selected", "highlight", "entity"],
            |world| world
                .get_resource::<DebugToggleState>()
                .map(|state| state.settings.selection),
            |world, on| {
                if let Some(mut state) = world.get_resource_mut::<DebugToggleState>() {
                    state.settings.selection = on;
                    if on {
                        state.settings.enabled = true;
                    }
                }
            }
        ),
        toggle!(
            "debug_render.bones",
            "Debug render overlay",
            "Skeleton bones",
            &["skeleton", "bones", "bone", "animation", "rig"],
            |world| world
                .get_resource::<DebugToggleState>()
                .map(|state| state.settings.bones),
            |world, on| {
                if let Some(mut state) = world.get_resource_mut::<DebugToggleState>() {
                    state.settings.bones = on;
                    if on {
                        state.settings.enabled = true;
                    }
                }
            }
        ),
        toggle!(
            "debug_render.weights",
            "Debug render overlay",
            "Skin weights",
            &["skin", "weights", "weight", "skinning", "joint"],
            |world| world
                .get_resource::<DebugToggleState>()
                .map(|state| state.settings.weights),
            |world, on| {
                if let Some(mut state) = world.get_resource_mut::<DebugToggleState>() {
                    state.settings.weights = on;
                    if on {
                        state.settings.enabled = true;
                    }
                }
            }
        ),
        // Physics 3D.
        toggle!(
            "physics3d.enabled",
            "Physics 3D",
            "Physics 3D overlay",
            &[
                "physics",
                "3d",
                "overlay",
                "collider",
                "colliders",
                "enable",
                "master"
            ],
            |world| world
                .get_resource::<PhysicsDebugSettings3D>()
                .map(|settings| settings.enabled),
            |world, on| {
                if let Some(mut settings) = world.get_resource_mut::<PhysicsDebugSettings3D>() {
                    settings.enabled = on;
                }
            }
        ),
        toggle!(
            "physics3d.colliders",
            "Physics 3D",
            "Colliders",
            &["physics", "3d", "colliders", "collider", "wireframe"],
            |world| world
                .get_resource::<PhysicsDebugSettings3D>()
                .map(|settings| settings.colliders),
            |world, on| {
                if let Some(mut settings) = world.get_resource_mut::<PhysicsDebugSettings3D>() {
                    settings.colliders = on;
                    if on {
                        settings.enabled = true;
                    }
                }
            }
        ),
        toggle!(
            "physics3d.axes",
            "Physics 3D",
            "Body axes",
            &["physics", "3d", "body", "axes", "axis"],
            |world| world
                .get_resource::<PhysicsDebugSettings3D>()
                .map(|settings| settings.axes),
            |world, on| {
                if let Some(mut settings) = world.get_resource_mut::<PhysicsDebugSettings3D>() {
                    settings.axes = on;
                    if on {
                        settings.enabled = true;
                    }
                }
            }
        ),
        toggle!(
            "physics3d.contacts",
            "Physics 3D",
            "Contacts",
            &["physics", "3d", "contacts", "contact", "collision"],
            |world| world
                .get_resource::<PhysicsDebugSettings3D>()
                .map(|settings| settings.contacts),
            |world, on| {
                if let Some(mut settings) = world.get_resource_mut::<PhysicsDebugSettings3D>() {
                    settings.contacts = on;
                    if on {
                        settings.enabled = true;
                    }
                }
            }
        ),
        toggle!(
            "physics3d.sensors",
            "Physics 3D",
            "Sensors",
            &["physics", "3d", "sensors", "sensor", "trigger"],
            |world| world
                .get_resource::<PhysicsDebugSettings3D>()
                .map(|settings| settings.sensors),
            |world, on| {
                if let Some(mut settings) = world.get_resource_mut::<PhysicsDebugSettings3D>() {
                    settings.sensors = on;
                    if on {
                        settings.enabled = true;
                    }
                }
            }
        ),
        // Physics 2D.
        toggle!(
            "physics2d.enabled",
            "Physics 2D",
            "Physics 2D overlay",
            &[
                "physics",
                "2d",
                "overlay",
                "collider",
                "colliders",
                "enable",
                "master"
            ],
            |world| world
                .get_resource::<PhysicsDebugSettings2D>()
                .map(|settings| settings.enabled),
            |world, on| {
                if let Some(mut settings) = world.get_resource_mut::<PhysicsDebugSettings2D>() {
                    settings.enabled = on;
                }
            }
        ),
        toggle!(
            "physics2d.colliders",
            "Physics 2D",
            "Colliders",
            &["physics", "2d", "colliders", "collider", "outline"],
            |world| world
                .get_resource::<PhysicsDebugSettings2D>()
                .map(|settings| settings.colliders),
            |world, on| {
                if let Some(mut settings) = world.get_resource_mut::<PhysicsDebugSettings2D>() {
                    settings.colliders = on;
                    if on {
                        settings.enabled = true;
                    }
                }
            }
        ),
        toggle!(
            "physics2d.axes",
            "Physics 2D",
            "Body axes",
            &["physics", "2d", "body", "axes", "axis"],
            |world| world
                .get_resource::<PhysicsDebugSettings2D>()
                .map(|settings| settings.axes),
            |world, on| {
                if let Some(mut settings) = world.get_resource_mut::<PhysicsDebugSettings2D>() {
                    settings.axes = on;
                    if on {
                        settings.enabled = true;
                    }
                }
            }
        ),
        toggle!(
            "physics2d.contacts",
            "Physics 2D",
            "Contacts",
            &["physics", "2d", "contacts", "contact", "collision"],
            |world| world
                .get_resource::<PhysicsDebugSettings2D>()
                .map(|settings| settings.contacts),
            |world, on| {
                if let Some(mut settings) = world.get_resource_mut::<PhysicsDebugSettings2D>() {
                    settings.contacts = on;
                    if on {
                        settings.enabled = true;
                    }
                }
            }
        ),
        toggle!(
            "physics2d.sensors",
            "Physics 2D",
            "Sensors",
            &["physics", "2d", "sensors", "sensor", "trigger"],
            |world| world
                .get_resource::<PhysicsDebugSettings2D>()
                .map(|settings| settings.sensors),
            |world, on| {
                if let Some(mut settings) = world.get_resource_mut::<PhysicsDebugSettings2D>() {
                    settings.sensors = on;
                    if on {
                        settings.enabled = true;
                    }
                }
            }
        ),
        // Transforms.
        toggle!(
            "transforms.enabled",
            "Transforms",
            "Transform debug overlay",
            &[
                "transform",
                "hierarchy",
                "parent",
                "child",
                "slots",
                "attachments",
                "overlay",
                "enable",
                "master"
            ],
            |world| world
                .get_resource::<TransformDebugSettings>()
                .map(|settings| settings.enabled),
            |world, on| {
                if let Some(mut settings) = world.get_resource_mut::<TransformDebugSettings>() {
                    settings.enabled = on;
                }
            }
        ),
        toggle!(
            "transforms.hierarchy",
            "Transforms",
            "Parent / child links",
            &["transform", "hierarchy", "parent", "child", "links", "axes"],
            |world| world
                .get_resource::<TransformDebugSettings>()
                .map(|settings| settings.hierarchy),
            |world, on| {
                if let Some(mut settings) = world.get_resource_mut::<TransformDebugSettings>() {
                    settings.hierarchy = on;
                    if on {
                        settings.enabled = true;
                    }
                }
            }
        ),
        toggle!(
            "transforms.slots",
            "Transforms",
            "Named slots",
            &["transform", "slot", "slots", "socket", "anchor", "joint"],
            |world| world
                .get_resource::<TransformDebugSettings>()
                .map(|settings| settings.slots),
            |world, on| {
                if let Some(mut settings) = world.get_resource_mut::<TransformDebugSettings>() {
                    settings.slots = on;
                    if on {
                        settings.enabled = true;
                    }
                }
            }
        ),
        toggle!(
            "transforms.attachments",
            "Transforms",
            "Attachments",
            &[
                "transform",
                "attachment",
                "attachments",
                "follow",
                "link",
                "held"
            ],
            |world| world
                .get_resource::<TransformDebugSettings>()
                .map(|settings| settings.attachments),
            |world, on| {
                if let Some(mut settings) = world.get_resource_mut::<TransformDebugSettings>() {
                    settings.attachments = on;
                    if on {
                        settings.enabled = true;
                    }
                }
            }
        ),
        // Audio.
        toggle!(
            "audio.enabled",
            "Audio",
            "Audio debug overlay",
            &[
                "audio", "sound", "overlay", "listener", "emitters", "enable", "master"
            ],
            |world| world
                .get_resource::<AudioDebugSettings>()
                .map(|settings| settings.enabled),
            |world, on| {
                if let Some(mut settings) = world.get_resource_mut::<AudioDebugSettings>() {
                    settings.enabled = on;
                }
            }
        ),
        toggle!(
            "audio.listener",
            "Audio",
            "Listener axes",
            &["audio", "listener", "axes", "axis"],
            |world| world
                .get_resource::<AudioDebugSettings>()
                .map(|settings| settings.listener),
            |world, on| {
                if let Some(mut settings) = world.get_resource_mut::<AudioDebugSettings>() {
                    settings.listener = on;
                    if on {
                        settings.enabled = true;
                    }
                }
            }
        ),
        toggle!(
            "audio.emitters",
            "Audio",
            "Emitters",
            &["audio", "emitters", "emitter", "sources", "source"],
            |world| world
                .get_resource::<AudioDebugSettings>()
                .map(|settings| settings.emitters),
            |world, on| {
                if let Some(mut settings) = world.get_resource_mut::<AudioDebugSettings>() {
                    settings.emitters = on;
                    if on {
                        settings.enabled = true;
                    }
                }
            }
        ),
        toggle!(
            "audio.distances",
            "Audio",
            "Distance rings",
            &["audio", "distance", "distances", "rings", "attenuation"],
            |world| world
                .get_resource::<AudioDebugSettings>()
                .map(|settings| settings.distances),
            |world, on| {
                if let Some(mut settings) = world.get_resource_mut::<AudioDebugSettings>() {
                    settings.distances = on;
                    if on {
                        settings.enabled = true;
                    }
                }
            }
        ),
        toggle!(
            "audio.zones",
            "Audio",
            "Zones",
            &["audio", "zones", "zone", "room", "reverb"],
            |world| world
                .get_resource::<AudioDebugSettings>()
                .map(|settings| settings.zones),
            |world, on| {
                if let Some(mut settings) = world.get_resource_mut::<AudioDebugSettings>() {
                    settings.zones = on;
                    if on {
                        settings.enabled = true;
                    }
                }
            }
        ),
        // UI debug.
        toggle!(
            "ui_debug.enabled",
            "UI debug",
            "UI debug overlay",
            &["ui", "debug", "overlay", "inspect", "enable", "master"],
            |world| world
                .get_resource::<UiDebugSettings>()
                .map(|settings| settings.enabled),
            |world, on| {
                if let Some(mut settings) = world.get_resource_mut::<UiDebugSettings>() {
                    settings.enabled = on;
                }
            }
        ),
        toggle!(
            "ui_debug.batches",
            "UI debug",
            "UI batches",
            &["ui", "debug", "batches", "batch", "draw"],
            |world| world
                .get_resource::<UiDebugSettings>()
                .map(|settings| settings.batches),
            |world, on| {
                if let Some(mut settings) = world.get_resource_mut::<UiDebugSettings>() {
                    settings.batches = on;
                    if on {
                        settings.enabled = true;
                    }
                }
            }
        ),
        toggle!(
            "ui_debug.clips",
            "UI debug",
            "UI clip rectangles",
            &["ui", "debug", "clips", "clip", "scissor", "rectangles"],
            |world| world
                .get_resource::<UiDebugSettings>()
                .map(|settings| settings.clips),
            |world, on| {
                if let Some(mut settings) = world.get_resource_mut::<UiDebugSettings>() {
                    settings.clips = on;
                    if on {
                        settings.enabled = true;
                    }
                }
            }
        ),
        toggle!(
            "ui_debug.focus",
            "UI debug",
            "UI focus & hover",
            &["ui", "debug", "focus", "hover"],
            |world| world
                .get_resource::<UiDebugSettings>()
                .map(|settings| settings.focus),
            |world, on| {
                if let Some(mut settings) = world.get_resource_mut::<UiDebugSettings>() {
                    settings.focus = on;
                    if on {
                        settings.enabled = true;
                    }
                }
            }
        ),
        toggle!(
            "ui_debug.text_quads",
            "UI debug",
            "UI text bounds",
            &["ui", "debug", "text", "bounds", "quads"],
            |world| world
                .get_resource::<UiDebugSettings>()
                .map(|settings| settings.text_quads),
            |world, on| {
                if let Some(mut settings) = world.get_resource_mut::<UiDebugSettings>() {
                    settings.text_quads = on;
                    if on {
                        settings.enabled = true;
                    }
                }
            }
        ),
    ];
    for setting in settings {
        registry.register(setting);
    }
}

#[cfg(test)]
mod tests {
    use ignit_debug_render::{BoundsMode, DebugRenderSettings};
    use ignit_ui::filtered_indices;

    use super::*;

    fn test_world() -> World {
        let mut world = World::new();
        ignit_ui::init(&mut world);
        world.insert_resource(DebugToggleState {
            key: None,
            modifiers: winit::keyboard::ModifiersState::empty(),
            was_pressed: false,
            settings: DebugRenderSettings::default(),
        });
        world.insert_resource(AudioDebugSettings::default());
        world.insert_resource(TransformDebugSettings::default());
        world.insert_resource(PhysicsDebugSettings2D::default());
        world.insert_resource(PhysicsDebugSettings3D::default());
        world.insert_resource(UiDebugSettings::default());
        register(&mut world);
        world
    }

    fn index_of(world: &World, id: &str) -> usize {
        world
            .get_resource::<QuickMenuRegistry>()
            .unwrap()
            .settings()
            .iter()
            .position(|setting| setting.id() == id)
            .unwrap_or_else(|| panic!("setting {id} registered"))
    }

    fn apply(world: &mut World, id: &str, change: QuickSettingChange) {
        let index = index_of(world, id);
        let setting = world
            .get_resource::<QuickMenuRegistry>()
            .unwrap()
            .setting(index)
            .unwrap();
        setting.apply(world, change);
    }

    #[test]
    fn registers_grouped_overlay_settings_in_order() {
        let world = test_world();
        let registry = world.get_resource::<QuickMenuRegistry>().unwrap();
        let sections: Vec<&'static str> = {
            let mut sections = Vec::new();
            for setting in registry.settings() {
                if sections.last().copied() != Some(setting.section()) {
                    sections.push(setting.section());
                }
            }
            sections
        };
        assert_eq!(
            sections,
            vec![
                "Debug render overlay",
                "Physics 3D",
                "Physics 2D",
                "Transforms",
                "Audio",
                "UI debug",
            ]
        );
        let all = filtered_indices(&registry, &world, "");
        assert_eq!(all.len(), registry.settings().len());
        assert_eq!(all.len(), 34);
    }

    #[test]
    fn fuzzy_queries_find_the_expected_settings() {
        let world = test_world();
        let registry = world.get_resource::<QuickMenuRegistry>().unwrap();
        let ids = |query: &str| -> Vec<&'static str> {
            filtered_indices(&registry, &world, query)
                .into_iter()
                .map(|index| registry.settings()[index].id())
                .collect()
        };
        assert!(ids("Sphere bounds").contains(&"debug_render.bounds"));
        assert!(ids("Model wireframes").contains(&"debug_render.wireframe"));
        assert!(ids("audio zones").contains(&"audio.zones"));
        assert!(ids("physics contacts").contains(&"physics3d.contacts"));
        assert!(ids("transform slots").contains(&"transforms.slots"));
        assert!(ids("transform hierarchy").contains(&"transforms.hierarchy"));
        assert!(ids("attachments").contains(&"transforms.attachments"));
        assert!(ids("completely missing").is_empty());
    }

    #[test]
    fn toggle_and_choice_actions_update_resources() {
        let mut world = test_world();
        apply(
            &mut world,
            "debug_render.enabled",
            QuickSettingChange::Activate,
        );
        assert!(
            world
                .get_resource::<DebugToggleState>()
                .unwrap()
                .settings
                .enabled
        );

        for expected in [
            BoundsMode::Spheres,
            BoundsMode::Boxes,
            BoundsMode::Both,
            BoundsMode::Off,
        ] {
            apply(
                &mut world,
                "debug_render.bounds",
                QuickSettingChange::Activate,
            );
            assert_eq!(
                world
                    .get_resource::<DebugToggleState>()
                    .unwrap()
                    .settings
                    .bounds,
                expected
            );
        }
        apply(
            &mut world,
            "debug_render.bounds",
            QuickSettingChange::Step(-1),
        );
        assert_eq!(
            world
                .get_resource::<DebugToggleState>()
                .unwrap()
                .settings
                .bounds,
            BoundsMode::Both
        );
        apply(
            &mut world,
            "debug_render.bounds",
            QuickSettingChange::Set(1),
        );
        assert_eq!(
            world
                .get_resource::<DebugToggleState>()
                .unwrap()
                .settings
                .bounds,
            BoundsMode::Spheres
        );

        apply(&mut world, "audio.emitters", QuickSettingChange::Activate);
        assert!(!world.get_resource::<AudioDebugSettings>().unwrap().emitters);
        apply(
            &mut world,
            "physics3d.colliders",
            QuickSettingChange::Activate,
        );
        assert!(
            !world
                .get_resource::<PhysicsDebugSettings3D>()
                .unwrap()
                .colliders
        );
        apply(
            &mut world,
            "physics2d.contacts",
            QuickSettingChange::Activate,
        );
        assert!(
            !world
                .get_resource::<PhysicsDebugSettings2D>()
                .unwrap()
                .contacts
        );
        apply(&mut world, "ui_debug.batches", QuickSettingChange::Activate);
        assert!(world.get_resource::<UiDebugSettings>().unwrap().batches);

        apply(&mut world, "transforms.slots", QuickSettingChange::Activate);
        assert!(
            !world
                .get_resource::<TransformDebugSettings>()
                .unwrap()
                .slots
        );
        apply(&mut world, "transforms.slots", QuickSettingChange::Activate);
        let transforms = world.get_resource::<TransformDebugSettings>().unwrap();
        assert!(transforms.slots);
        assert!(
            transforms.enabled,
            "re-enabling a transform category enables the master overlay"
        );
    }

    #[test]
    fn enabling_a_category_also_enables_its_master_overlay() {
        let mut world = test_world();
        apply(
            &mut world,
            "debug_render.bounds",
            QuickSettingChange::Set(1),
        );
        {
            let debug = world.get_resource::<DebugToggleState>().unwrap();
            assert_eq!(debug.settings.bounds, BoundsMode::Spheres);
            assert!(debug.settings.enabled);
        }
        apply(
            &mut world,
            "debug_render.enabled",
            QuickSettingChange::Activate,
        );
        assert!(
            !world
                .get_resource::<DebugToggleState>()
                .unwrap()
                .settings
                .enabled
        );
        apply(
            &mut world,
            "debug_render.wireframe",
            QuickSettingChange::Activate,
        );
        assert!(
            world
                .get_resource::<DebugToggleState>()
                .unwrap()
                .settings
                .enabled
        );

        apply(&mut world, "physics3d.axes", QuickSettingChange::Activate);
        {
            let physics = world.get_resource::<PhysicsDebugSettings3D>().unwrap();
            assert!(physics.axes && physics.enabled);
        }
        apply(&mut world, "physics2d.axes", QuickSettingChange::Activate);
        {
            let physics = world.get_resource::<PhysicsDebugSettings2D>().unwrap();
            assert!(physics.axes && physics.enabled);
        }

        if let Some(mut audio) = world.get_resource_mut::<AudioDebugSettings>() {
            audio.listener = false;
        }
        apply(&mut world, "audio.listener", QuickSettingChange::Activate);
        {
            let audio = world.get_resource::<AudioDebugSettings>().unwrap();
            assert!(audio.listener && audio.enabled);
        }

        apply(&mut world, "ui_debug.batches", QuickSettingChange::Activate);
        {
            let ui = world.get_resource::<UiDebugSettings>().unwrap();
            assert!(ui.batches && ui.enabled);
        }
    }

    #[test]
    fn settings_without_their_modules_are_hidden() {
        let mut world = World::new();
        ignit_ui::init(&mut world);
        world.insert_resource(DebugToggleState {
            key: None,
            modifiers: winit::keyboard::ModifiersState::empty(),
            was_pressed: false,
            settings: DebugRenderSettings::default(),
        });
        register(&mut world);
        let registry = world.get_resource::<QuickMenuRegistry>().unwrap();
        let ids: Vec<&'static str> = filtered_indices(&registry, &world, "")
            .into_iter()
            .map(|index| registry.settings()[index].id())
            .collect();
        assert!(ids.contains(&"debug_render.enabled"));
        assert!(ids.contains(&"ui_debug.enabled"));
        assert!(ids.iter().all(|id| {
            !id.starts_with("audio.")
                && !id.starts_with("physics2d.")
                && !id.starts_with("physics3d.")
        }));
    }
}
