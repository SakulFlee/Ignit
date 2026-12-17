//! Shelf-packed multi-page R8 alpha atlas with LRU page eviction.

use std::collections::HashMap;

use cosmic_text::{CacheKey, SwashContent, SwashImage};

/// Resolved location of a rasterized glyph inside a [`GlyphPage`].
#[derive(Clone, Copy, Debug)]
pub struct AtlasGlyph {
    /// Index of the [`GlyphPage`] holding the glyph's pixels.
    pub page: usize,
    /// Page-local texture coordinates `[u0, v0, u1, v1]`, normalized by the
    /// page size and inset by half a texel to avoid sampling neighboring
    /// glyphs.
    pub uv: [f32; 4],
    /// Glyph placement `[left, top, width, height]` in pixels, carried from the
    /// swash image placement.
    pub placement: [i32; 4],
}

struct Shelf {
    x: u32,
    y: u32,
    row_h: u32,
}

/// One square R8 alpha page of the glyph atlas.
pub struct GlyphPage {
    /// Edge length of the page in pixels. The pixel buffer holds
    /// `size * size` bytes.
    pub size: u32,
    /// Row-major 8-bit coverage values, one byte per pixel.
    pub pixels: Vec<u8>,
    /// Whether the pixels changed since the last
    /// [`GlyphAtlas::take_dirty_pages`] call.
    pub dirty: bool,
    shelf: Shelf,
    /// Frame number of the most recent access, used for LRU eviction.
    pub last_used: u64,
}

impl GlyphPage {
    fn new(size: u32) -> Self {
        Self {
            size,
            pixels: vec![0; (size * size) as usize],
            dirty: true,
            shelf: Shelf {
                x: 0,
                y: 0,
                row_h: 0,
            },
            last_used: 0,
        }
    }

    fn clear(&mut self) {
        self.pixels.fill(0);
        self.shelf = Shelf {
            x: 0,
            y: 0,
            row_h: 0,
        };
        self.dirty = true;
    }
}

/// Shelf-packed, multi-page R8 alpha atlas with LRU page eviction.
pub struct GlyphAtlas {
    /// Allocated pages. Index `0` always exists; additional pages are appended
    /// on demand up to the configured maximum.
    pub pages: Vec<GlyphPage>,
    location: HashMap<CacheKey, AtlasGlyph>,
    page_size: u32,
    max_pages: usize,
    frame: u64,
    /// Number of glyphs newly copied into atlas pages.
    pub rasterizations: u64,
    /// Number of glyph lookups served from a resident page.
    pub cache_hits: u64,
    /// Number of pages cleared to make room for new glyphs.
    pub evictions: u64,
}

impl GlyphAtlas {
    /// Creates an atlas with a single `page_size` × `page_size` page and room
    /// for at most `max_pages` pages (clamped to at least one).
    ///
    /// ```
    /// use ignit_ui_text::GlyphAtlas;
    ///
    /// let mut atlas = GlyphAtlas::new(64, 2);
    /// assert_eq!(atlas.page_size(), 64);
    /// assert_eq!(atlas.page_count(), 1);
    /// assert_eq!(atlas.take_dirty_pages(), vec![0]);
    /// ```
    pub fn new(page_size: u32, max_pages: usize) -> Self {
        Self {
            pages: vec![GlyphPage::new(page_size)],
            location: HashMap::new(),
            page_size,
            max_pages: max_pages.max(1),
            frame: 0,
            rasterizations: 0,
            cache_hits: 0,
            evictions: 0,
        }
    }

    /// Returns the edge length of each page in pixels.
    pub fn page_size(&self) -> u32 {
        self.page_size
    }

    /// Returns the number of pages currently allocated.
    pub fn page_count(&self) -> usize {
        self.pages.len()
    }

    /// Advances the atlas frame counter.
    ///
    /// Call once per frame so LRU page replacement tracks which pages have
    /// been used recently.
    pub fn begin_frame(&mut self) {
        self.frame = self.frame.wrapping_add(1);
    }

    /// Looks up a resident glyph and marks its page as recently used.
    ///
    /// Returns `None` when the key is not present in the atlas.
    pub fn get(&mut self, key: CacheKey) -> Option<AtlasGlyph> {
        let glyph = *self.location.get(&key)?;
        if let Some(page) = self.pages.get_mut(glyph.page) {
            page.last_used = self.frame;
        }
        self.cache_hits += 1;
        Some(glyph)
    }

    /// Ensures a glyph is resident and returns its atlas coordinates.
    ///
    /// Glyphs already present are returned from the lookup cache. Images that
    /// are not alpha masks or have zero width or height are rejected.
    pub fn insert(&mut self, key: CacheKey, image: &SwashImage) -> Option<AtlasGlyph> {
        if let Some(glyph) = self.get(key) {
            return Some(glyph);
        }
        if image.content != SwashContent::Mask {
            return None;
        }
        let width = image.placement.width;
        let height = image.placement.height;
        if width == 0 || height == 0 {
            return None;
        }

        let pad = 1;
        let mut page_index = self
            .pages
            .iter()
            .position(|page| {
                page.shelf.x + width + pad <= page.size && page.shelf.y + height + pad <= page.size
            })
            .unwrap_or_else(|| {
                if self.pages.len() < self.max_pages {
                    self.pages.push(GlyphPage::new(self.page_size));
                    self.pages.len() - 1
                } else {
                    self.evict_lru_page()
                }
            });

        let page = &mut self.pages[page_index];
        if page.shelf.x + width + pad > page.size {
            page.shelf.x = 0;
            page.shelf.y += page.shelf.row_h + pad;
            page.shelf.row_h = 0;
        }
        if page.shelf.y + height + pad > page.size {
            // The chosen page cannot fit the glyph; clear the least recently
            // used page and try again from its top-left corner.
            page_index = self.evict_lru_page();
            self.pages[page_index].clear();
        }

        let page = &mut self.pages[page_index];
        let x = page.shelf.x;
        let y = page.shelf.y;
        for row in 0..height {
            let src = (row * width) as usize;
            let dst = ((y + row) * page.size + x) as usize;
            page.pixels[dst..dst + width as usize]
                .copy_from_slice(&image.data[src..src + width as usize]);
        }
        page.shelf.x += width + pad;
        page.shelf.row_h = page.shelf.row_h.max(height);
        page.dirty = true;
        page.last_used = self.frame;

        let half_texel = 0.5 / page.size as f32;
        let glyph = AtlasGlyph {
            page: page_index,
            uv: [
                x as f32 / page.size as f32 + half_texel,
                y as f32 / page.size as f32 + half_texel,
                (x + width) as f32 / page.size as f32 - half_texel,
                (y + height) as f32 / page.size as f32 - half_texel,
            ],
            placement: [
                image.placement.left,
                image.placement.top,
                width as i32,
                height as i32,
            ],
        };
        self.location.insert(key, glyph);
        self.rasterizations += 1;
        Some(glyph)
    }

    fn evict_lru_page(&mut self) -> usize {
        let index = self
            .pages
            .iter()
            .enumerate()
            .min_by_key(|(_, page)| page.last_used)
            .map(|(index, _)| index)
            .unwrap_or(0);
        self.location.retain(|_, glyph| glyph.page != index);
        self.pages[index].clear();
        self.evictions += 1;
        index
    }

    /// Returns page indices whose pixels changed since the last call.
    ///
    /// Marks each reported page clean, so a following call only returns pages
    /// modified afterwards.
    pub fn take_dirty_pages(&mut self) -> Vec<usize> {
        let mut dirty = Vec::new();
        for (index, page) in self.pages.iter_mut().enumerate() {
            if page.dirty {
                page.dirty = false;
                dirty.push(index);
            }
        }
        dirty
    }
}
