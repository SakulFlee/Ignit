//! # Ignit Text
//!
//! Text rendering for the Ignit engine using SDF (Signed Distance Fields).
//!
//! Provides:
//! - [`FontData`] — font loading and glyph metrics
//! - [`SdfAtlas`] — texture atlas for SDF glyphs
//! - Text mesh generation for both 2D screen-space and 3D billboard rendering
//!
//! ## Quick Start
//!
//! ```
//! use ignit_text::{DefaultFont, TextConfig, generate_text_mesh};
//!
//! // Load the bundled Inter font (or use `FontData::from_bytes` for your own).
//! let font = DefaultFont::load();
//!
//! let config = TextConfig {
//!     font_size: 24.0,
//!     ..Default::default()
//! };
//!
//! // A generated mesh uses placeholder UVs until an SDF atlas is supplied.
//! let vertices = generate_text_mesh("Hello, World!", &font, &config, None);
//! assert!(!vertices.is_empty());
//! ```
#![warn(missing_docs)]

pub mod atlas;
pub mod font;
pub mod text_mesh;

pub use atlas::{SdfAtlas, ShelfPacker};
pub use font::{FontData, GlyphInfo};
pub use text_mesh::{
    DEFAULT_ATLAS_SIZE, TextConfig, generate_billboard_text_mesh, generate_text_mesh, measure_text,
};

/// The default font embedded in the binary.
///
/// Uses Inter, a font designed for screens and UI, by The Inter Project
/// Authors. It is licensed under the SIL Open Font License 1.1; the full
/// notice is in `assets/Inter-OFL.txt`.
pub struct DefaultFont;

impl DefaultFont {
    /// Returns the default Inter font as raw bytes.
    pub fn bytes() -> &'static [u8] {
        include_bytes!("../assets/default.ttf")
    }

    /// Returns a FontData loaded from the bundled default font.
    pub fn load() -> FontData {
        FontData::from_bytes(Self::bytes()).expect("Failed to load default font")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn font_loading() {
        let font_data = include_bytes!("../assets/default.ttf");
        let font = FontData::from_bytes(font_data);
        assert!(font.is_ok());
    }

    #[test]
    fn text_rendering_pipeline() {
        let font_data = include_bytes!("../assets/default.ttf");
        let mut font = FontData::from_bytes(font_data).unwrap();

        let config = TextConfig {
            font_size: 32.0,
            color: [1.0, 0.0, 0.0, 1.0],
            ..Default::default()
        };

        let vertices = generate_text_mesh("Test", &mut font, &config, None);
        assert!(!vertices.is_empty());

        let (width, height) = measure_text("Test", &font, 32.0);
        assert!(width > 0.0);
        assert!(height > 0.0);
    }
}
