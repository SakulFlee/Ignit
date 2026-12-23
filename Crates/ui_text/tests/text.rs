//! Integration tests for UI text shaping, the glyph atlas, and text editing.

use ignit_ui::{UiKey, UiModifiers, UiTextMeasure, UiTextStyle, UiTextWrap};
use ignit_ui_text::{FontStack, TextEditState, TextEngine, UiClipboard};

fn style(size: f32) -> UiTextStyle {
    UiTextStyle {
        size,
        ..Default::default()
    }
}

#[test]
fn shaping_wraps_and_caches() {
    let mut engine = TextEngine::new();
    let text = "The quick brown fox jumps over the lazy dog";
    let first = engine.shape(text, &style(16.0), 120.0);
    assert!(first.lines.len() > 1);
    assert!(first.width <= 121.0);
    assert!(first.height > 0.0);
    let misses = engine.stats().cache_misses;
    let second = engine.shape(text, &style(16.0), 120.0);
    assert_eq!(engine.stats().cache_misses, misses);
    assert!(engine.stats().cache_hits > 0);
    assert_eq!(first.width, second.width);
}

#[test]
fn centered_glyphs_align_ink_bounds_to_the_line_center() {
    let mut engine = TextEngine::new();
    for symbol in ["↔", "↻", "↗", "⊕", "❖", "○"] {
        let style = UiTextStyle {
            size: 17.0,
            weight: 600,
            center_glyphs: true,
            ..Default::default()
        };
        let shaped = engine.shape(symbol, &style, 200.0);
        let line = &shaped.lines[0];
        let glyph = shaped
            .glyphs
            .iter()
            .find(|glyph| glyph.rect[2] > 0.0 && glyph.rect[3] > 0.0)
            .expect("visible glyph");
        let glyph_center = glyph.rect[1] + glyph.rect[3] * 0.5;
        let line_center = line.y + line.height * 0.5;
        assert!(
            (glyph_center - line_center).abs() < 0.01,
            "{symbol} glyph center {glyph_center} != line center {line_center}"
        );
    }
}

#[test]
fn default_shaping_keeps_baseline_alignment() {
    let mut engine = TextEngine::new();
    let plain = style(17.0);
    let rotate = engine.shape("↻", &plain, 200.0);
    let glyph = &rotate.glyphs[0];
    let glyph_center = glyph.rect[1] + glyph.rect[3] * 0.5;
    let line_center = rotate.lines[0].height * 0.5;
    assert!(
        (glyph_center - line_center).abs() > 1.0,
        "default shaping should keep the font's baseline placement"
    );
}

#[test]
fn measurement_tracks_scale_and_width() {
    let mut engine = TextEngine::new();
    let text = "Scale-aware UI text";
    let measured = engine.measure(text, &style(18.0), Some(140.0));
    assert!(measured.width <= 141.0);
    assert!(measured.height > 0.0);
    let before = engine.stats().cache_misses;
    engine.set_scale(2.0);
    let _ = engine.measure(text, &style(18.0), Some(140.0));
    assert!(engine.stats().cache_misses > before);
}

#[test]
fn wrapping_modes_differ() {
    let mut engine = TextEngine::new();
    let mut no_wrap = style(16.0);
    no_wrap.wrap = UiTextWrap::NoWrap;
    let shaped = engine.shape("one two three four", &no_wrap, 60.0);
    assert_eq!(shaped.lines.len(), 1);

    let word = style(16.0);
    let shaped = engine.shape("one two three four", &word, 60.0);
    assert!(shaped.lines.len() > 1);
}

#[test]
fn quads_and_atlas_pages() {
    let mut engine = TextEngine::with_atlas(FontStack::default(), 64, 2);
    engine.begin_frame();
    let shaped = engine.shape("Atlas glyph coverage 0123456789", &style(16.0), 200.0);
    let quads = engine.quads(&shaped);
    assert!(!quads.is_empty());
    for quad in &quads {
        assert!(quad.uv[2] >= quad.uv[0]);
        assert!(quad.uv[3] >= quad.uv[1]);
        assert!(quad.rect[2] > 0.0);
        assert!(quad.rect[3] > 0.0);
    }
    assert!(!engine.atlas.take_dirty_pages().is_empty());
}

#[test]
fn atlas_evicts_when_full() {
    let mut engine = TextEngine::with_atlas(FontStack::default(), 32, 1);
    engine.begin_frame();
    let text = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";
    let shaped = engine.shape(text, &style(18.0), 400.0);
    let _ = engine.quads(&shaped);
    assert!(engine.atlas.evictions > 0);
    assert_eq!(engine.atlas.page_count(), 1);
}

#[test]
fn hit_mapping_selects_nearest_glyph() {
    let mut engine = TextEngine::new();
    let shaped = engine.shape("abcd", &style(24.0), 400.0);
    let glyph = &shaped.glyphs[2];
    let cursor = engine.hit_to_cursor(
        &shaped,
        glyph.rect[0] + glyph.rect[2] * 0.75,
        glyph.rect[1] + glyph.rect[3] * 0.5,
    );
    assert!(cursor >= 2);
    let (x, y) = engine
        .cursor_position(&shaped, cursor)
        .expect("cursor position");
    assert!(x.is_finite());
    assert!(y.is_finite());
}

#[test]
fn editing_operations_and_selection() {
    let mut edit = TextEditState::new("hello");
    edit.backspace();
    assert_eq!(edit.text, "hell");
    edit.insert_text("o!");
    assert_eq!(edit.text, "hello!");

    edit.home(false);
    edit.move_right(true);
    edit.move_right(true);
    assert_eq!(edit.selected_text(), "he");
    edit.insert_text("HE");
    assert_eq!(edit.text, "HEllo!");

    edit.select_all();
    assert_eq!(edit.selected_text(), "HEllo!");
    edit.delete_selection();
    assert!(edit.text.is_empty());
}

#[test]
fn nowrap_text_shapes_past_the_viewport_width() {
    let mut engine = TextEngine::new();
    let mut style = style(16.0);
    style.wrap = ignit_ui::UiTextWrap::NoWrap;
    let shaped = engine.shape(
        "a long single line that should not be cut at the viewport",
        &style,
        80.0,
    );
    assert!(shaped.width > 80.0);
    let last = shaped.glyphs.last().expect("glyphs");
    assert!(last.rect[0] > 80.0, "last glyph at {}", last.rect[0]);
}

#[test]
fn long_words_wrap_at_glyph_boundaries() {
    let mut engine = TextEngine::new();
    let shaped = engine.shape("Supercalifragilisticexpialidocious", &style(16.0), 100.0);
    assert!(shaped.lines.len() > 1, "long word did not wrap");
    assert!(
        shaped.width <= 101.0,
        "shaped width {} exceeds the field",
        shaped.width
    );
    for line in &shaped.lines {
        assert!(line.width <= 101.0, "line width {}", line.width);
    }
}

#[test]
fn wrapped_lines_use_global_byte_offsets() {
    let mut engine = TextEngine::new();
    let shaped = engine.shape(
        "alpha beta gamma delta epsilon zeta eta theta",
        &style(16.0),
        100.0,
    );
    assert!(shaped.lines.len() > 1);
    for pair in shaped.lines.windows(2) {
        assert!(pair[1].start >= pair[0].end);
    }
    assert!(
        shaped
            .glyphs
            .windows(2)
            .all(|pair| pair[0].start <= pair[1].start)
    );
}

#[test]
fn caret_sits_on_empty_lines() {
    let mut engine = TextEngine::new();
    let shaped = engine.shape("a\n\nb", &style(16.0), 200.0);
    assert_eq!(shaped.lines.len(), 3);
    let empty = &shaped.lines[1];
    let caret = engine
        .cursor_rect(&shaped, empty.start)
        .expect("caret rect");
    assert_eq!(caret[1], empty.y);
    assert_eq!(caret[3], empty.height);
}

#[test]
fn selection_rects_cover_each_visual_line() {
    let mut engine = TextEngine::new();
    let shaped = engine.shape("ab\ncd", &style(16.0), 200.0);
    assert!(shaped.lines.len() >= 2);
    let rects = engine.selection_rects(&shaped, 0, 5);
    assert!(rects.len() >= 2, "rects: {rects:?}");
    assert!(rects[0][1] < rects[1][1]);
}

#[test]
fn selection_rect_matches_the_shaped_run() {
    let mut engine = TextEngine::new();
    let shaped = engine.shape("hello world", &style(16.0), 300.0);
    let rect = engine
        .selection_rect(&shaped, 1, 6)
        .expect("selection rectangle");
    assert!(rect[2] > 0.0);
    assert_eq!(rect[1], shaped.lines[0].y);
    assert_eq!(rect[3], shaped.lines[0].height);

    let hit = engine.hit_to_cursor(&shaped, rect[0] + rect[2] * 0.5, rect[1] + 2.0);
    assert!((1..=6).contains(&hit), "hit was {hit}");
}

#[test]
fn clipboard_copy_cut_paste() {
    struct MockClipboard {
        text: Option<String>,
    }
    impl UiClipboard for MockClipboard {
        fn get_text(&mut self) -> Option<String> {
            self.text.clone()
        }

        fn set_text(&mut self, text: String) {
            self.text = Some(text);
        }
    }

    let mut clipboard = MockClipboard { text: None };
    let mut edit = TextEditState::new("copy me");
    edit.select_all();
    edit.copy(&mut clipboard);
    assert_eq!(clipboard.text.as_deref(), Some("copy me"));

    edit.set_text("cut me");
    edit.select_all();
    edit.cut(&mut clipboard);
    assert_eq!(clipboard.text.as_deref(), Some("cut me"));
    assert!(edit.text.is_empty());

    edit.paste(&mut clipboard);
    assert_eq!(edit.text, "cut me");
}

#[test]
fn enter_submits_and_typing_inserts() {
    let mut edit = TextEditState::new("");
    let mut modifiers = UiModifiers::default();
    assert!(!edit.handle_key(UiKey::Character('a'), modifiers));
    assert_eq!(edit.text, "a");
    modifiers.shift = true;
    assert!(!edit.handle_key(UiKey::Character('B'), modifiers));
    assert_eq!(edit.text, "aB");
    modifiers.shift = false;
    assert!(edit.handle_key(UiKey::Enter, modifiers));
    assert!(!edit.handle_key(UiKey::Escape, modifiers));
}

#[test]
fn steady_state_cache_hit_rate_exceeds_ninety_five_percent() {
    let mut engine = TextEngine::new();
    let text = "Steady state UI label";
    let sized = style(16.0);
    for _ in 0..100 {
        let _ = engine.shape(text, &sized, 200.0);
    }
    let stats = engine.stats();
    let total = stats.cache_hits + stats.cache_misses;
    assert!(total > 0);
    assert!(
        stats.cache_hits as f64 / total as f64 > 0.95,
        "cache hit rate was {:.3}",
        stats.cache_hits as f64 / total as f64
    );
}

#[test]
fn measurement_is_finite_at_one_and_a_half_and_two_x() {
    let mut engine = TextEngine::new();
    for scale in [1.0, 1.5, 2.0] {
        engine.set_scale(scale);
        let size = engine.measure("Scaled", &style(16.0), Some(200.0));
        assert!(size.width.is_finite() && size.width > 0.0);
        assert!(size.height.is_finite() && size.height > 0.0);
    }
}

#[test]
fn integrates_with_core_layout_measurement() {
    use ignit_ecs::World;
    use ignit_ui::{UiBuilder, UiDocumentNode, UiLayout, UiView};

    let mut world = World::new();
    ignit_ui::init(&mut world);
    let mut root = UiDocumentNode::new("root")
        .layout(UiLayout::column().size(300.0, 200.0).padding(10.0))
        .child(UiDocumentNode::new("label").text("measured by cosmic-text"));
    root.view = Some(UiView::new(300.0, 200.0));
    UiBuilder::new().root(root).build(&mut world).unwrap();
    let mut engine = TextEngine::new();
    let stats = ignit_ui::update(&mut world, &mut engine);
    assert_eq!(stats.roots, 1);
    assert!(stats.nodes >= 2);
    let label = world
        .get_resource::<ignit_ui::UiForest>()
        .unwrap()
        .find(&"label".into())
        .unwrap();
    let computed = world
        .get_component_store::<ignit_ui::UiComputed>()
        .unwrap()
        .get_component(label.index)
        .copied()
        .unwrap();
    assert!(computed.rect.height > 0.0);
}

#[test]
fn caret_after_spaces_remains_visible() {
    let mut engine = TextEngine::new();
    let shaped = engine.shape("a ", &style(16.0), 200.0);
    let caret = engine.cursor_rect(&shaped, 2).expect("caret exists");
    assert!(caret[0] > 0.0);
    assert!(caret[3] > 0.0);

    let empty_space = engine.shape(" ", &style(16.0), 200.0);
    let caret = engine
        .cursor_rect(&empty_space, 1)
        .expect("caret after space");
    assert!(caret[0] >= 0.0);
}

#[test]
fn color_change_invalidates_shaped_cache() {
    let mut engine = TextEngine::new();
    let white = UiTextStyle {
        color: ignit_ui::UiColor::rgba([1.0, 1.0, 1.0, 1.0]),
        ..style(16.0)
    };
    let black = UiTextStyle {
        color: ignit_ui::UiColor::rgba([0.0, 0.0, 0.0, 1.0]),
        ..style(16.0)
    };
    let first = engine.shape("Theme text", &white, 200.0);
    let second = engine.shape("Theme text", &black, 200.0);
    assert_eq!(first.glyphs[0].color, [1.0, 1.0, 1.0, 1.0]);
    assert_eq!(second.glyphs[0].color, [0.0, 0.0, 0.0, 1.0]);
}
