//! Colours and metrics, in one place.
//!
//! Layout asks the theme for a role ("the selected row", "dim text") and never
//! writes a literal colour, so a second theme is a second table rather than a
//! second pass through the paint code.

use crate::entry::Kind;
use crate::geom::Color;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Theme {
    /// Top bar, sidebar and status bar.
    pub chrome: Color,
    /// The file list.
    pub surface: Color,
    /// Every other row.
    pub surface_alt: Color,
    pub border: Color,
    pub hover: Color,
    pub selected: Color,
    pub accent: Color,
    pub text: Color,
    pub text_dim: Color,
    pub text_faint: Color,
    pub field: Color,
    pub error: Color,
    pub warn: Color,
    pub folder: Color,
    /// Dimming drawn behind the palette.
    pub backdrop: Color,
    /// The palette and other floating panels.
    pub overlay: Color,
}

impl Theme {
    pub const fn dark() -> Theme {
        Theme {
            chrome: Color::hex(0x12151a),
            surface: Color::hex(0x181b22),
            surface_alt: Color::hex(0x1a1e26),
            border: Color::hex(0x262b36),
            hover: Color::hex(0x222836),
            selected: Color::hex(0x2b3755),
            accent: Color::hex(0x8b93ff),
            text: Color::hex(0xe4e7ef),
            text_dim: Color::hex(0xa8afc0),
            text_faint: Color::hex(0x7a8296),
            field: Color::hex(0x0e1014),
            error: Color::hex(0xff6b6b),
            warn: Color::hex(0xffc061),
            folder: Color::hex(0x8b93ff),
            backdrop: Color::hex(0x000000).alpha(140),
            overlay: Color::hex(0x1d212a),
        }
    }

    /// The icon colour for a kind of file.
    pub fn kind(&self, kind: Kind) -> Color {
        match kind {
            Kind::Dir => self.folder,
            Kind::Code => Color::hex(0x6cc7a8),
            Kind::Doc => Color::hex(0x8fb4ff),
            Kind::Rich => Color::hex(0xe08a8a),
            Kind::Image => Color::hex(0xd6a3ff),
            Kind::Archive => Color::hex(0xe0b872),
            Kind::File | Kind::Other => self.text_faint,
        }
    }
}

impl Default for Theme {
    fn default() -> Theme {
        Theme::dark()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// WCAG relative luminance, so the contrast claim below is computed, not judged.
    fn luminance(c: Color) -> f64 {
        let ch = |v: u8| {
            let s = f64::from(v) / 255.0;
            if s <= 0.039_28 {
                s / 12.92
            } else {
                ((s + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * ch(c.r) + 0.7152 * ch(c.g) + 0.0722 * ch(c.b)
    }

    fn contrast(a: Color, b: Color) -> f64 {
        let (la, lb) = (luminance(a), luminance(b));
        (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
    }

    #[test]
    fn text_is_readable_on_every_background_it_is_drawn_on() {
        let t = Theme::dark();
        for bg in [t.chrome, t.surface, t.surface_alt, t.selected, t.hover, t.overlay, t.field] {
            assert!(contrast(t.text, bg) >= 7.0, "primary text needs AAA contrast");
            assert!(contrast(t.text_dim, bg) >= 4.5, "secondary text needs AA contrast");
            assert!(contrast(t.text_faint, bg) >= 3.0, "faint text is for large or incidental labels");
        }
    }

    #[test]
    fn the_selected_row_is_distinguishable_from_an_unselected_one() {
        let t = Theme::dark();
        assert!(contrast(t.selected, t.surface) >= 1.3);
        assert_ne!(t.surface, t.surface_alt);
        assert_ne!(t.hover, t.surface);
    }

    #[test]
    fn every_kind_has_an_icon_colour_that_shows_on_the_list() {
        let t = Theme::dark();
        for v in 1u8..=8 {
            let k = Kind::from_u8(v).expect("defined kind");
            assert!(contrast(t.kind(k), t.surface) >= 3.0, "{k:?} icon is too faint");
        }
    }
}
