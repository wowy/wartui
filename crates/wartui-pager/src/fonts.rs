//! The one font the Pager draws in, JetBrains Mono Bold, and the sizes the screens use.
//!
//! The atlas is embedded, so the payload is one binary and a build needs no FreeType.
//! `tools/pager/fonts.sh` renders it from a pinned release at exactly [`Fonts::SMALL`],
//! [`Fonts::BODY`], [`Fonts::TITLE`] and [`Fonts::BIG`], for the landscape rotation only: an atlas
//! holds every size and rotation it was rendered for, and a size it lacks is drawn at the nearest
//! it has, which would break the screens' measurements. Bold, monospaced and no smaller than 12 px,
//! so it reads at arm's length in a car.
//!
//! The atlas holds ASCII 32 to 126 and `°`. pagerctl skips any other character without moving the
//! pen, so `crate::wording` writes nothing else.

use std::io;

use pagerctl::{Font, Rotation};

/// The landscape rotation every screen is laid out for.
const ROTATION: Rotation = Rotation::R270;

/// The embedded font.
#[derive(Clone)]
pub struct Fonts {
    font: Font,
}

impl Fonts {
    /// Headers, footers, lists and the fleet's problem line.
    pub const SMALL: u8 = 12;
    /// A screen's rows, a strip cell's label and the fleet's first fault.
    pub const BODY: u8 = 16;
    /// A screen's title.
    pub const TITLE: u8 = 20;
    /// The fleet's unique AP count, read at a glance from the driver's seat.
    pub const BIG: u8 = 64;

    /// The embedded atlas.
    ///
    /// # Errors
    /// When the atlas does not parse, which a test rules out.
    pub fn load() -> io::Result<Self> {
        let bytes = include_bytes!("../fonts/JetBrainsMono-Bold.fatlas");
        Ok(Self { font: Font::from_bytes(bytes.to_vec())? })
    }

    /// The font, for drawing.
    #[must_use]
    pub const fn font(&self) -> &Font {
        &self.font
    }

    /// How far `text` advances at `size`.
    #[must_use]
    pub fn width(&self, text: &str, size: u8) -> i32 {
        self.font.text_width(text, f64::from(size), ROTATION)
    }

    /// The height of a line at `size`.
    #[must_use]
    pub fn line(&self, size: u8) -> i32 {
        self.font.line_height(f64::from(size), ROTATION)
    }
}

impl std::fmt::Debug for Fonts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Fonts").finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::Fonts;

    #[test]
    fn fonts_load_when_atlas_is_embedded() {
        let fonts = Fonts::load().expect("the embedded atlas parses");
        for size in [Fonts::SMALL, Fonts::BODY, Fonts::TITLE, Fonts::BIG] {
            assert!(fonts.line(size) > 0, "size {size}");
        }
    }

    #[test]
    fn fonts_measure_larger_when_size_grows() {
        // Each size is its own in the atlas: a missing one falls back to the nearest, and two
        // sizes would measure alike.
        let fonts = Fonts::load().unwrap();
        let widths = [Fonts::SMALL, Fonts::BODY, Fonts::TITLE, Fonts::BIG]
            .map(|size| fonts.width("N14", size));
        assert!(widths.windows(2).all(|pair| pair[0] < pair[1]), "{widths:?}");
    }

    #[test]
    fn fonts_measure_degree_sign_when_atlas_has_it() {
        let fonts = Fonts::load().unwrap();
        assert!(fonts.width("°", Fonts::SMALL) > 0);
    }
}
