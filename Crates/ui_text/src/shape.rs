//! cosmic-text shaping, cached layout, and atlas-backed glyph quads.

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

use cosmic_text::{
    Attrs, Buffer, CacheKey, Ellipsize, EllipsizeHeightLimit, FontSystem, Metrics, Shaping,
    SwashCache, Wrap,
};
use ignit_ui::{UiColor, UiSize, UiTextMeasure, UiTextStyle, UiTextWrap};

use crate::atlas::GlyphAtlas;
use crate::font::{FontStack, build_font_system, family_for};

/// One positioned glyph produced by shaping.
///
/// Whitespace and other non-rasterized glyphs appear as zero-size rectangles
/// that still carry their advance and byte range, so carets can be placed
/// after them.
#[derive(Clone, Debug)]
pub struct ShapedGlyph {
    /// cosmic-text cache key identifying the rasterized glyph bitmap.
    pub cache_key: CacheKey,
    /// Glyph rectangle `[x, y, width, height]` in logical shaped coordinates,
    /// relative to the text origin.
    pub rect: [f32; 4],
    /// Resolved RGBA fill color for the glyph.
    pub color: [f32; 4],
    /// Start byte offset of the glyph's source range in the full text.
    pub start: usize,
    /// End byte offset of the glyph's source range in the full text.
    pub end: usize,
    /// Horizontal advance of the glyph in logical units.
    pub advance: f32,
}

/// One visual line of shaped text.
#[derive(Clone, Debug)]
pub struct ShapedLine {
    /// Top edge of the line in logical shaped coordinates.
    pub y: f32,
    /// Height of the line in logical units.
    pub height: f32,
    /// Measured width of the line in logical units.
    pub width: f32,
    /// Start byte offset of the line in the full text.
    pub start: usize,
    /// End byte offset of the line in the full text.
    pub end: usize,
}

/// Result of shaping a string with a style and maximum width.
#[derive(Clone, Debug, Default)]
pub struct ShapedText {
    /// Positioned glyphs in visual order.
    pub glyphs: Vec<ShapedGlyph>,
    /// Visual lines with their metrics and byte ranges.
    pub lines: Vec<ShapedLine>,
    /// Widest horizontal extent of the shaped text in logical units.
    pub width: f32,
    /// Total height of all visual lines in logical units.
    pub height: f32,
}

impl ShapedText {
    /// Returns `true` when shaping produced no glyphs.
    pub fn is_empty(&self) -> bool {
        self.glyphs.is_empty()
    }
}

/// Atlas-backed quad ready to be recorded by the UI renderer.
#[derive(Clone, Copy, Debug)]
pub struct TextQuad {
    /// Destination rectangle `[x, y, width, height]` in logical shaped
    /// coordinates, relative to the text origin.
    pub rect: [f32; 4],
    /// Page-local texture coordinates `[u0, v0, u1, v1]`.
    pub uv: [f32; 4],
    /// RGBA tint color for the quad.
    pub color: [f32; 4],
    /// Index of the [`GlyphPage`](crate::GlyphPage) that holds this glyph.
    pub page: usize,
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct TextKey {
    text: String,
    size_bits: u32,
    line_height_bits: u32,
    family: Option<String>,
    weight: u16,
    wrap: u8,
    ellipsis: bool,
    center_glyphs: bool,
    width_bits: u32,
    scale_bits: u32,
    color_bits: [u32; 4],
}

/// Shaping engine that owns the font system, rasterization cache, layout
/// cache, and multi-page R8 glyph atlas.
pub struct TextEngine {
    font_system: FontSystem,
    swash_cache: SwashCache,
    /// Multi-page glyph atlas populated by [`quads`](Self::quads).
    pub atlas: GlyphAtlas,
    stack: FontStack,
    default_family: String,
    scale: f32,
    cache: HashMap<TextKey, Arc<ShapedText>>,
    order: VecDeque<TextKey>,
    max_cached: usize,
    /// Number of [`shape`](Self::shape) calls served from the layout cache.
    pub cache_hits: u64,
    /// Number of [`shape`](Self::shape) calls that required shaping.
    pub cache_misses: u64,
}

impl TextEngine {
    /// Creates an engine using the default [`FontStack`] and only the embedded
    /// default font (no host system fonts).
    ///
    /// ```
    /// use ignit_ui::UiTextStyle;
    /// use ignit_ui_text::TextEngine;
    ///
    /// let mut engine = TextEngine::new();
    /// let style = UiTextStyle {
    ///     size: 16.0,
    ///     ..Default::default()
    /// };
    /// let shaped = engine.shape("Hello", &style, 200.0);
    /// assert_eq!(shaped.lines.len(), 1);
    /// ```
    pub fn new() -> Self {
        Self::with_font_stack(FontStack::default(), false)
    }

    /// Creates an engine using the default [`FontStack`] with host system
    /// fonts also loaded for fallback coverage.
    pub fn with_system_fonts() -> Self {
        Self::with_font_stack(FontStack::default(), true)
    }

    /// Creates an engine with an explicit font stack, optionally loading host
    /// system fonts. The embedded default font is always available, and the
    /// resolved primary family becomes the default sans-serif family.
    pub fn with_font_stack(stack: FontStack, system_fonts: bool) -> Self {
        let setup = build_font_system(&stack, system_fonts);
        Self {
            font_system: setup.system,
            swash_cache: SwashCache::new(),
            atlas: GlyphAtlas::new(2048, 6),
            stack,
            default_family: setup.default_family,
            scale: 1.0,
            cache: HashMap::new(),
            order: VecDeque::new(),
            max_cached: 512,
            cache_hits: 0,
            cache_misses: 0,
        }
    }

    /// Creates an engine with an explicit font stack and custom glyph atlas
    /// geometry. Host system fonts are not loaded.
    pub fn with_atlas(stack: FontStack, page_size: u32, max_pages: usize) -> Self {
        let setup = build_font_system(&stack, false);
        Self {
            font_system: setup.system,
            swash_cache: SwashCache::new(),
            atlas: GlyphAtlas::new(page_size, max_pages),
            stack,
            default_family: setup.default_family,
            scale: 1.0,
            cache: HashMap::new(),
            order: VecDeque::new(),
            max_cached: 512,
            cache_hits: 0,
            cache_misses: 0,
        }
    }

    /// Returns the resolved primary family used as the default sans-serif face.
    pub fn default_family(&self) -> &str {
        &self.default_family
    }

    /// Returns the configured [`FontStack`].
    pub fn font_stack(&self) -> &FontStack {
        &self.stack
    }

    /// Sets the shaping and rasterization scale, clamped to `0.5..=4.0`.
    ///
    /// Changing the scale clears the shaped-text cache so layouts are
    /// recomputed at the new scale.
    pub fn set_scale(&mut self, scale: f32) {
        let scale = scale.clamp(0.5, 4.0);
        if (self.scale - scale).abs() > f32::EPSILON {
            self.scale = scale;
            self.cache.clear();
            self.order.clear();
        }
    }

    /// Returns the current shaping and rasterization scale.
    pub fn scale(&self) -> f32 {
        self.scale
    }

    /// Advances the atlas frame counter.
    ///
    /// Call once per frame before shaping and building quads so LRU page
    /// tracking reflects recent glyph use.
    pub fn begin_frame(&mut self) {
        self.atlas.begin_frame();
    }

    /// Shapes `text` with `style` within `max_width` and returns the cached
    /// layout.
    ///
    /// Widths are clamped to at least `1.0`. Results are kept in a bounded LRU
    /// cache keyed by the text, resolved style, width, scale, and color.
    pub fn shape(&mut self, text: &str, style: &UiTextStyle, max_width: f32) -> Arc<ShapedText> {
        let width = max_width.max(1.0);
        let color = resolve_color(&style.color);
        let key = TextKey {
            text: text.to_string(),
            size_bits: style.size.to_bits(),
            line_height_bits: style.line_height.unwrap_or(style.size * 1.25).to_bits(),
            family: style.family.clone(),
            weight: style.weight,
            wrap: wrap_id(style.wrap),
            ellipsis: style.ellipsis,
            center_glyphs: style.center_glyphs,
            width_bits: width.to_bits(),
            scale_bits: self.scale.to_bits(),
            color_bits: color.map(f32::to_bits),
        };
        if let Some(shaped) = self.cache.get(&key) {
            self.cache_hits += 1;
            return Arc::clone(shaped);
        }
        self.cache_misses += 1;

        let shaped = Arc::new(self.shape_uncached(text, style, width));
        if self.cache.len() >= self.max_cached
            && let Some(oldest) = self.order.pop_front()
        {
            self.cache.remove(&oldest);
        }
        self.order.push_back(key.clone());
        self.cache.insert(key, Arc::clone(&shaped));
        shaped
    }

    fn shape_uncached(&mut self, text: &str, style: &UiTextStyle, width: f32) -> ShapedText {
        let line_height = style.line_height.unwrap_or(style.size * 1.25);
        let mut buffer = Buffer::new(&mut self.font_system, Metrics::new(style.size, line_height));
        buffer.set_size(Some(width), None);
        buffer.set_wrap(match style.wrap {
            UiTextWrap::NoWrap => Wrap::None,
            // Break overlong words at glyph boundaries instead of letting them
            // run past the field or container.
            UiTextWrap::Word => Wrap::WordOrGlyph,
            UiTextWrap::Glyph => Wrap::Glyph,
        });
        if style.ellipsis {
            buffer.set_ellipsize(Ellipsize::End(EllipsizeHeightLimit::Height(line_height)));
        }
        let family = family_for(&self.stack, style);
        let attrs = Attrs::new()
            .family(family)
            .weight(cosmic_text::Weight(style.weight));
        buffer.set_text(text, &attrs, Shaping::Advanced, None);
        buffer.shape_until_scroll(&mut self.font_system, false);

        let color = resolve_color(&style.color);
        let scale = self.scale.max(0.5);
        let mut logical_offsets = Vec::with_capacity(buffer.lines.len());
        let mut offset = 0;
        for line in &buffer.lines {
            logical_offsets.push(offset);
            offset += line.text().len() + 1;
        }
        let mut shaped = ShapedText::default();
        for run in buffer.layout_runs() {
            let mut line_start = usize::MAX;
            let mut line_end = 0usize;
            for glyph in run.glyphs {
                let physical = glyph.physical((0.0, run.line_y), scale);
                let glyph_rect = if let Some(image) = self
                    .swash_cache
                    .get_image(&mut self.font_system, physical.cache_key)
                    && image.placement.width > 0
                    && image.placement.height > 0
                {
                    [
                        physical.x as f32 / scale + image.placement.left as f32 / scale,
                        physical.y as f32 / scale - image.placement.top as f32 / scale,
                        image.placement.width as f32 / scale,
                        image.placement.height as f32 / scale,
                    ]
                } else {
                    // Spaces and other non-rasterized glyphs still need an
                    // advance so the caret can sit after them.
                    [
                        glyph.x + glyph.x_offset * glyph.font_size,
                        run.line_y,
                        0.0,
                        0.0,
                    ]
                };
                let line_offset = logical_offsets.get(run.line_i).copied().unwrap_or(0);
                shaped.glyphs.push(ShapedGlyph {
                    cache_key: physical.cache_key,
                    rect: glyph_rect,
                    color,
                    start: line_offset + glyph.start,
                    end: line_offset + glyph.end,
                    advance: glyph.w,
                });
                line_start = line_start.min(line_offset + glyph.start);
                line_end = line_end.max(line_offset + glyph.end);
                shaped.width = shaped.width.max(glyph.x + glyph.w);
            }
            let offset = logical_offsets.get(run.line_i).copied().unwrap_or(0);
            shaped.lines.push(ShapedLine {
                y: run.line_top,
                height: run.line_height,
                width: run.line_w,
                start: if line_start == usize::MAX {
                    offset
                } else {
                    line_start
                },
                end: line_end.max(offset),
            });
            shaped.height += run.line_height;
        }
        if style.center_glyphs {
            for line in &shaped.lines {
                let mut min_y = f32::INFINITY;
                let mut max_y = f32::NEG_INFINITY;
                for glyph in &shaped.glyphs {
                    if glyph.start >= line.start
                        && glyph.end <= line.end
                        && glyph.rect[2] > 0.0
                        && glyph.rect[3] > 0.0
                    {
                        min_y = min_y.min(glyph.rect[1]);
                        max_y = max_y.max(glyph.rect[1] + glyph.rect[3]);
                    }
                }
                if min_y.is_finite() && max_y.is_finite() {
                    let delta = line.y + line.height * 0.5 - (min_y + max_y) * 0.5;
                    for glyph in &mut shaped.glyphs {
                        if glyph.start >= line.start && glyph.end <= line.end {
                            glyph.rect[1] += delta;
                        }
                    }
                }
            }
        }
        shaped
    }

    /// Resolves atlas UVs for a shaped run and rasterizes any missing glyphs.
    ///
    /// Call once per frame before recording draw commands. Glyphs that cannot
    /// be rasterized or inserted into the atlas are skipped.
    pub fn quads(&mut self, shaped: &ShapedText) -> Vec<TextQuad> {
        let mut quads = Vec::with_capacity(shaped.glyphs.len());
        for glyph in &shaped.glyphs {
            let Some(image) = self
                .swash_cache
                .get_image(&mut self.font_system, glyph.cache_key)
            else {
                continue;
            };
            let Some(atlas_glyph) = self.atlas.insert(glyph.cache_key, image) else {
                continue;
            };
            quads.push(TextQuad {
                rect: glyph.rect,
                uv: atlas_glyph.uv,
                color: glyph.color,
                page: atlas_glyph.page,
            });
        }
        quads
    }

    /// Maps a point `(x, y)` relative to the text origin to the nearest byte
    /// cursor index.
    ///
    /// Coordinates outside the lines snap to the last line, and points inside a
    /// glyph map to its start or end depending on which half was hit.
    pub fn hit_to_cursor(&mut self, shaped: &ShapedText, x: f32, y: f32) -> usize {
        let line = shaped
            .lines
            .iter()
            .find(|line| y >= line.y && y <= line.y + line.height)
            .or_else(|| shaped.lines.last());
        let Some(line) = line else {
            return 0;
        };
        let mut best = line.end;
        for glyph in shaped
            .glyphs
            .iter()
            .filter(|glyph| glyph.start >= line.start && glyph.end <= line.end)
        {
            if x < glyph.rect[0] {
                best = glyph.start;
                break;
            }
            if x <= glyph.rect[0] + glyph.rect[2] {
                best = if x < glyph.rect[0] + glyph.rect[2] * 0.5 {
                    glyph.start
                } else {
                    glyph.end
                };
                break;
            }
            best = glyph.end;
        }
        best
    }

    /// Returns the caret top-left position `(x, y)` in shaped coordinates for
    /// byte offset `cursor`, or `None` when no line contains the cursor.
    pub fn cursor_position(&mut self, shaped: &ShapedText, cursor: usize) -> Option<(f32, f32)> {
        let line = shaped
            .lines
            .iter()
            .find(|line| cursor >= line.start && cursor <= line.end)?;
        let glyph = shaped
            .glyphs
            .iter()
            .find(|glyph| cursor >= glyph.start && cursor <= glyph.end);
        let x = match glyph {
            Some(glyph) if cursor >= glyph.end => glyph.rect[0] + glyph.advance,
            Some(glyph) => glyph.rect[0],
            None => 0.0,
        };
        Some((x, line.y))
    }

    /// Returns the caret rectangle `[x, y, width, height]` in shaped
    /// coordinates for byte offset `cursor`.
    ///
    /// The caret width is `1.5` logical units. Unpositionable cursors fall
    /// back to the origin with a height of `16.0`, so this always returns
    /// `Some`.
    pub fn cursor_rect(&mut self, shaped: &ShapedText, cursor: usize) -> Option<[f32; 4]> {
        let (x, y) = self.cursor_position(shaped, cursor).unwrap_or((0.0, 0.0));
        let height = shaped
            .lines
            .iter()
            .find(|line| cursor >= line.start && cursor <= line.end)
            .map_or(16.0, |line| line.height);
        Some([x, y, 1.5, height])
    }

    /// Highlight rectangles for a selection, one per visual line.
    ///
    /// `start` and `end` are byte offsets and may be given in either order.
    /// Returns an empty vector when the selection is empty.
    pub fn selection_rects(
        &mut self,
        shaped: &ShapedText,
        start: usize,
        end: usize,
    ) -> Vec<[f32; 4]> {
        let (start, end) = if start <= end {
            (start, end)
        } else {
            (end, start)
        };
        if start == end {
            return Vec::new();
        }
        let mut rects = Vec::new();
        for line in &shaped.lines {
            let line_start = start.max(line.start);
            let line_end = end.min(line.end);
            if line_start > line_end {
                continue;
            }
            let x0 = if line_start <= line.start {
                0.0
            } else {
                self.cursor_position(shaped, line_start)
                    .map_or(0.0, |(x, _)| x)
            };
            let x1 = if line_end >= line.end {
                line.width
            } else {
                self.cursor_position(shaped, line_end)
                    .map_or(line.width, |(x, _)| x)
            };
            rects.push([x0.min(x1), line.y, (x1 - x0).abs().max(1.0), line.height]);
        }
        rects
    }

    /// First highlight rectangle for a selection, in shaped coordinates.
    ///
    /// See [`selection_rects`](Self::selection_rects) for multi-line
    /// selections and offset ordering.
    pub fn selection_rect(
        &mut self,
        shaped: &ShapedText,
        start: usize,
        end: usize,
    ) -> Option<[f32; 4]> {
        self.selection_rects(shaped, start, end).into_iter().next()
    }

    /// Returns a snapshot of layout-cache and glyph-atlas counters.
    pub fn stats(&self) -> TextStats {
        TextStats {
            cache_hits: self.cache_hits,
            cache_misses: self.cache_misses,
            rasterizations: self.atlas.rasterizations,
            atlas_hits: self.atlas.cache_hits,
            atlas_pages: self.atlas.page_count(),
            evictions: self.atlas.evictions,
        }
    }
}

impl Default for TextEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl UiTextMeasure for TextEngine {
    fn measure(&mut self, text: &str, style: &UiTextStyle, max_width: Option<f32>) -> UiSize {
        let width = max_width.unwrap_or(100_000.0);
        let shaped = self.shape(text, style, width);
        UiSize::new(shaped.width.ceil(), shaped.height.ceil())
    }

    fn cursor_index(
        &mut self,
        text: &str,
        style: &UiTextStyle,
        max_width: f32,
        x: f32,
        y: f32,
    ) -> usize {
        let shaped = self.shape(text, style, max_width.max(1.0));
        self.hit_to_cursor(&shaped, x, y)
    }

    fn line_bounds(
        &mut self,
        text: &str,
        style: &UiTextStyle,
        max_width: f32,
        cursor: usize,
    ) -> (usize, usize) {
        let shaped = self.shape(text, style, max_width.max(1.0));
        let line = shaped
            .lines
            .iter()
            .find(|line| cursor >= line.start && cursor <= line.end)
            .or_else(|| shaped.lines.last());
        line.map_or((0, text.len()), |line| (line.start, line.end))
    }

    fn vertical_cursor(
        &mut self,
        text: &str,
        style: &UiTextStyle,
        max_width: f32,
        cursor: usize,
        up: bool,
        goal_x: f32,
    ) -> usize {
        let shaped = self.shape(text, style, max_width.max(1.0));
        let Some(index) = shaped
            .lines
            .iter()
            .position(|line| cursor >= line.start && cursor <= line.end)
        else {
            return cursor;
        };
        let target = if up {
            index.checked_sub(1)
        } else {
            (index + 1 < shaped.lines.len()).then_some(index + 1)
        };
        let Some(target) = target else {
            return cursor;
        };
        let line = &shaped.lines[target];
        self.hit_to_cursor(&shaped, goal_x, line.y + line.height * 0.5)
    }

    fn cursor_rect(
        &mut self,
        text: &str,
        style: &UiTextStyle,
        max_width: f32,
        cursor: usize,
    ) -> Option<[f32; 4]> {
        let shaped = self.shape(text, style, max_width.max(1.0));
        TextEngine::cursor_rect(self, &shaped, cursor)
    }
}

/// Snapshot of shaping-cache and glyph-atlas counters for diagnostics.
#[derive(Clone, Copy, Debug, Default)]
pub struct TextStats {
    /// Number of [`TextEngine::shape`] calls served from the layout cache.
    pub cache_hits: u64,
    /// Number of [`TextEngine::shape`] calls that required shaping.
    pub cache_misses: u64,
    /// Number of glyphs newly copied into atlas pages.
    pub rasterizations: u64,
    /// Number of glyph lookups served from a resident atlas page.
    pub atlas_hits: u64,
    /// Number of atlas pages currently allocated.
    pub atlas_pages: usize,
    /// Number of atlas pages evicted to make room for new glyphs.
    pub evictions: u64,
}

fn wrap_id(wrap: UiTextWrap) -> u8 {
    match wrap {
        UiTextWrap::NoWrap => 0,
        UiTextWrap::Word => 1,
        UiTextWrap::Glyph => 2,
    }
}

fn resolve_color(color: &UiColor) -> [f32; 4] {
    match color {
        UiColor::Rgba(color) => *color,
        UiColor::Token(_) => [1.0, 1.0, 1.0, 1.0],
    }
}
