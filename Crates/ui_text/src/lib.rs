//! # Ignit UI text
//!
//! `ignit_ui_text` provides the text stack for Ignit's ECS-native UI:
//!
//! - **Shaping and measurement** with upstream `cosmic-text 0.19`.
//!   [`TextEngine`] owns the font system, a bounded shaped-text cache, and
//!   glyph rasterization. It implements [`ignit_ui::UiTextMeasure`] so Taffy
//!   layout can measure text runs, find line bounds, and position carets.
//!   [`TextEngine::shape`] turns a string and [`ignit_ui::UiTextStyle`] into a
//!   shared [`ShapedText`] containing positioned [`ShapedGlyph`]s and
//!   [`ShapedLine`] metrics; [`ShapedGlyph::cache_key`] identifies the
//!   rasterized glyph bitmap from cosmic-text's swash cache.
//! - **R8 multi-page glyph atlas.** [`GlyphAtlas`] shelf-packs 8-bit alpha
//!   glyph bitmaps into square [`GlyphPage`] buffers. It grows by appending
//!   pages up to a configured maximum and evicts the least recently used page
//!   when full. [`TextEngine::quads`] resolves each shaped glyph to a
//!   [`TextQuad`] with page-local UVs; renderers upload pages reported by
//!   [`GlyphAtlas::take_dirty_pages`].
//! - **Font configuration.** [`FontStack`] is the ordered family fallback list
//!   used when a style does not specify a family. Fonts are resolved against
//!   the embedded default font, optionally extended with host system fonts.
//! - **Text editing model.** [`TextEditState`] is a display- and
//!   platform-independent single/multi-line buffer with byte-offset cursor and
//!   selection state, character- and word-wise movement, UTF-8-safe deletion,
//!   copy/cut/paste, and hit testing/caret geometry through [`TextEngine`].
//! - **Clipboard abstraction.** Editing operations use the [`UiClipboard`]
//!   trait rather than a concrete platform API. [`SystemClipboard`] wraps the
//!   desktop system clipboard and falls back to an in-memory buffer on mobile
//!   targets (or when no display clipboard can be opened), so headless tests
//!   can inject a mock clipboard without a window server.
//!
//! # Example
//!
//! ```
//! use ignit_ui::UiTextStyle;
//! use ignit_ui_text::{TextEditState, TextEngine};
//!
//! let mut engine = TextEngine::new();
//! let style = UiTextStyle {
//!     size: 16.0,
//!     ..Default::default()
//! };
//! let shaped = engine.shape("Hello, Ignit", &style, 240.0);
//! assert!(!shaped.is_empty());
//!
//! let mut edit = TextEditState::new("Hello");
//! edit.insert_text(", world");
//! assert_eq!(edit.text, "Hello, world");
//! ```
#![warn(missing_docs)]

pub mod atlas;
pub mod edit;
pub mod font;
pub mod shape;

pub use atlas::{AtlasGlyph, GlyphAtlas, GlyphPage};
pub use edit::{SystemClipboard, TextEditState, UiClipboard};
pub use font::FontStack;
pub use shape::{ShapedGlyph, ShapedLine, ShapedText, TextEngine, TextQuad, TextStats};
