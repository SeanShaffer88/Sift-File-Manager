//! What a frame looks like, described without naming a renderer.
//!
//! Layout produces a [`Scene`] — rectangles, lines and runs of text in logical
//! pixels — and a [`HitMap`] saying which region means what. A backend's whole job
//! is to draw the first and report pointer positions for the second. Because both
//! are plain data, a test can ask "is the selected row painted in the selection
//! colour?" or "what does a click at (300, 120) mean?" with no window.

use crate::command::Command;
use crate::geom::{Color, Point, Rect};
use crate::view::SortKey;
use std::borrow::Cow;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Align {
    Left,
    Center,
    Right,
}

/// One drawing instruction. Text borrows from the application state where it can,
/// so painting a row copies no strings.
#[derive(Debug, Clone, PartialEq)]
pub enum DrawCmd<'a> {
    /// A filled rectangle; `radius` rounds its corners.
    Rect { rect: Rect, color: Color, radius: f32 },
    /// A straight stroke. Icons are built from these, so no glyph has to exist
    /// in whatever font the backend happens to load.
    Line { a: Point, b: Point, width: f32, color: Color },
    /// A single line of text, vertically centred on `y`, anchored at `x` by
    /// `align`, and never drawn outside `clip`.
    Text { x: f32, y: f32, text: Cow<'a, str>, size: f32, color: Color, align: Align, clip: Rect },
}

/// A frame's worth of drawing, back to front.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Scene<'a> {
    pub cmds: Vec<DrawCmd<'a>>,
}

impl<'a> Scene<'a> {
    pub fn rect(&mut self, rect: Rect, color: Color) {
        self.rounded(rect, color, 0.0);
    }

    pub fn rounded(&mut self, rect: Rect, color: Color, radius: f32) {
        if !rect.is_empty() && color.a != 0 {
            self.cmds.push(DrawCmd::Rect { rect, color, radius });
        }
    }

    pub fn line(&mut self, a: Point, b: Point, width: f32, color: Color) {
        self.cmds.push(DrawCmd::Line { a, b, width, color });
    }

    /// A one-pixel outline, drawn as four rectangles so it is crisp on any backend.
    pub fn outline(&mut self, r: Rect, color: Color) {
        self.rect(Rect::new(r.x, r.y, r.w, 1.0), color);
        self.rect(Rect::new(r.x, r.bottom() - 1.0, r.w, 1.0), color);
        self.rect(Rect::new(r.x, r.y, 1.0, r.h), color);
        self.rect(Rect::new(r.right() - 1.0, r.y, 1.0, r.h), color);
    }

    /// Text is skipped when it is empty or has nowhere to go.
    pub fn text(
        &mut self,
        anchor: Point,
        text: impl Into<Cow<'a, str>>,
        size: f32,
        color: Color,
        align: Align,
        clip: Rect,
    ) {
        let text = text.into();
        if !text.is_empty() && !clip.is_empty() {
            self.cmds.push(DrawCmd::Text { x: anchor.x, y: anchor.y, text, size, color, align, clip });
        }
    }

    /// Every piece of text in the scene, in paint order. For tests and diagnostics.
    pub fn texts(&self) -> impl Iterator<Item = &str> {
        self.cmds.iter().filter_map(|c| match c {
            DrawCmd::Text { text, .. } => Some(text.as_ref()),
            _ => None,
        })
    }
}

/// What a region of the window means when the pointer is on it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hit {
    /// A row, by display position.
    Row(usize),
    /// A column header.
    Header(SortKey),
    /// A breadcrumb, by index into the crumb trail.
    Crumb(usize),
    /// A sidebar place, by index.
    Place(usize),
    /// A button that runs a command.
    Button(Command),
    /// The empty part of the address bar: click to type a path.
    PathBar,
    FilterBox,
    /// The field over a row whose name is being typed.
    RenameBox,
    ScrollThumb,
    ScrollTrack,
    /// A palette result, by index.
    PaletteItem(usize),
    /// The palette's own panel: a click here must not close it.
    PalettePanel,
    /// The dimmed area behind the palette: a click here closes it.
    Backdrop,
    /// An entry of the right-click menu, by index.
    MenuItem(usize),
    /// The menu's own panel, around and between its entries: a click here
    /// must not close it.
    MenuPanel,
}

/// The pointer shape a region asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Cursor {
    #[default]
    Arrow,
    /// The I-beam: clicking here starts typing.
    Text,
    /// A drag in progress whose release would move what it carries.
    Move,
    /// A drag in progress whose release would copy what it carries.
    Copy,
    /// A drag in progress that is over nowhere a drop could land.
    NoDrop,
}

impl Hit {
    pub fn cursor(self) -> Cursor {
        match self {
            Hit::PathBar | Hit::FilterBox | Hit::RenameBox => Cursor::Text,
            _ => Cursor::Arrow,
        }
    }
}

/// The clickable regions of a frame. Later regions are on top.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct HitMap {
    regions: Vec<(Rect, Hit)>,
}

impl HitMap {
    pub fn push(&mut self, rect: Rect, hit: Hit) {
        if !rect.is_empty() {
            self.regions.push((rect, hit));
        }
    }

    /// The topmost region containing `p`.
    pub fn at(&self, p: Point) -> Option<Hit> {
        self.regions.iter().rev().find(|(r, _)| r.contains(p)).map(|&(_, h)| h)
    }

    /// The rectangle registered for `hit`, if it is on screen. For tests: it lets
    /// one say "click the Size header" instead of hard-coding a coordinate.
    pub fn rect_of(&self, hit: Hit) -> Option<Rect> {
        self.regions.iter().rev().find(|(_, h)| *h == hit).map(|&(r, _)| r)
    }

    pub fn len(&self) -> usize {
        self.regions.len()
    }

    pub fn is_empty(&self) -> bool {
        self.regions.is_empty()
    }
}

/// How wide text is. Implemented by whatever draws it; layout only needs advances.
pub trait TextMeasure {
    /// The horizontal advance of `ch` at `size` logical pixels.
    fn advance(&mut self, ch: char, size: f32) -> f32;
}

/// A measurer with one width for every character: half an em. Deterministic, so
/// layout tests do not depend on a font.
#[derive(Debug, Clone, Copy, Default)]
pub struct FixedMeasure;

impl TextMeasure for FixedMeasure {
    fn advance(&mut self, _ch: char, size: f32) -> f32 {
        size * 0.5
    }
}

pub fn text_width(m: &mut dyn TextMeasure, text: &str, size: f32) -> f32 {
    text.chars().map(|c| m.advance(c, size)).sum()
}

/// `text` if it fits in `max_w`, otherwise as much of it as fits followed by an
/// ellipsis. Borrowed when nothing had to be cut.
///
/// `max_w` is exact: text a millionth of a pixel wider than it is cut like any
/// other. So `max_w` has to be room the layout really has, never a figure worked
/// back from the width of `text` itself. In floating point `(w + pad) - pad` is
/// not always `w`, and a label handed its own width that way is sometimes cut,
/// and when it is short, dropped. Text that is to be drawn at its own width
/// needs no fitting; and text given exactly [`text_width`] of room does fit.
pub fn fit<'a>(m: &mut dyn TextMeasure, text: &'a str, size: f32, max_w: f32) -> Cow<'a, str> {
    const ELLIPSIS: char = '\u{2026}';
    if max_w <= 0.0 {
        return Cow::Borrowed("");
    }
    let mut used = 0.0f32;
    let mut overflow_at = None;
    for (i, c) in text.char_indices() {
        used += m.advance(c, size);
        if used > max_w {
            overflow_at = Some(i);
            break;
        }
    }
    if overflow_at.is_none() {
        return Cow::Borrowed(text);
    }
    let budget = max_w - m.advance(ELLIPSIS, size);
    let mut used = 0.0f32;
    let mut end = 0usize;
    for (i, c) in text.char_indices() {
        let w = m.advance(c, size);
        if used + w > budget {
            break;
        }
        used += w;
        end = i + c.len_utf8();
    }
    if end == 0 {
        // Not even one character and the ellipsis fit: draw nothing rather than
        // an ellipsis that says something was there and shows none of it.
        return Cow::Borrowed("");
    }
    let mut s = String::with_capacity(end + ELLIPSIS.len_utf8());
    s.push_str(text[..end].trim_end());
    s.push(ELLIPSIS);
    Cow::Owned(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_topmost_region_wins() {
        let mut h = HitMap::default();
        h.push(Rect::new(0.0, 0.0, 100.0, 100.0), Hit::Backdrop);
        h.push(Rect::new(10.0, 10.0, 20.0, 20.0), Hit::PaletteItem(0));
        assert_eq!(h.at(Point::new(15.0, 15.0)), Some(Hit::PaletteItem(0)));
        assert_eq!(h.at(Point::new(50.0, 50.0)), Some(Hit::Backdrop));
        assert_eq!(h.at(Point::new(500.0, 50.0)), None);
        h.push(Rect::new(0.0, 0.0, 0.0, 10.0), Hit::PathBar);
        assert_eq!(h.len(), 2, "an empty region is not registered");
        assert_eq!(h.rect_of(Hit::Backdrop), Some(Rect::new(0.0, 0.0, 100.0, 100.0)));
    }

    #[test]
    fn text_that_fits_is_borrowed_untouched() {
        let mut m = FixedMeasure;
        // 12 px text: 6 px per character.
        assert_eq!(text_width(&mut m, "abcd", 12.0), 24.0);
        let out = fit(&mut m, "abcd", 12.0, 24.0);
        assert!(matches!(out, Cow::Borrowed("abcd")));
    }

    #[test]
    fn text_that_does_not_fit_is_cut_with_an_ellipsis_inside_the_width() {
        let mut m = FixedMeasure;
        let out = fit(&mut m, "statement-of-work.md", 12.0, 60.0);
        assert_eq!(out, "statement\u{2026}");
        assert!(text_width(&mut m, &out, 12.0) <= 60.0);
        // Never ends in a space before the ellipsis.
        assert_eq!(fit(&mut m, "ab cdefgh", 12.0, 24.0), "ab\u{2026}");
        // Multi-byte characters are cut on a boundary.
        assert_eq!(fit(&mut m, "日本語のファイル", 12.0, 30.0), "日本語の\u{2026}");
    }

    /// A different width for every character and none of them round: what a
    /// font gives, and what `FixedMeasure` does not.
    struct Uneven;

    impl TextMeasure for Uneven {
        fn advance(&mut self, ch: char, size: f32) -> f32 {
            size * (300 + (ch as u32).wrapping_mul(37) % 500) as f32 / 1000.0
        }
    }

    #[test]
    fn text_given_exactly_its_own_width_fits_whatever_the_font() {
        let mut m = Uneven;
        for text in ["C:\\", "/", "w", "Users", "Program Files", "statement-of-work.md", "日本語のファイル"] {
            for size in [10.5f32, 11.5, 12.0, 13.0, 14.0] {
                let width = text_width(&mut m, text, size);
                assert!(matches!(fit(&mut m, text, size, width), Cow::Borrowed(t) if t == text), "{text:?} at {size}");
            }
        }
    }

    /// The other half, and the reason `fit` must not be handed a width worked
    /// back from the text: adding padding and taking it off again does not
    /// always give the width back, and then the text no longer fits.
    #[test]
    fn a_width_worked_back_from_the_text_is_sometimes_a_hair_short() {
        let mut m = Uneven;
        let mut short = 0;
        for letter in 'A'..='Z' {
            let text = format!("{letter}:\\");
            let width = text_width(&mut m, &text, 13.0);
            let round_trip = (width + 16.0) - 16.0;
            assert!((round_trip - width).abs() < 0.0001, "{text}: {width} came back as {round_trip}");
            if round_trip < width {
                short += 1;
                assert_ne!(fit(&mut m, &text, 13.0, round_trip), text, "{text} is cut by a hair");
            }
        }
        assert!(short > 0, "no drive lost a hair, so this test shows nothing");
    }

    #[test]
    fn no_room_means_no_text() {
        let mut m = FixedMeasure;
        assert_eq!(fit(&mut m, "abc", 12.0, 0.0), "");
        assert_eq!(fit(&mut m, "abc", 12.0, 5.0), "", "narrower than one character");
        assert_eq!(fit(&mut m, "abc", 12.0, 8.0), "", "a lone ellipsis says nothing");
    }

    #[test]
    fn empty_and_invisible_things_are_not_emitted() {
        let mut s = Scene::default();
        let clip = Rect::new(0.0, 0.0, 10.0, 10.0);
        s.text(Point::new(0.0, 0.0), "", 12.0, Color::rgb(1, 1, 1), Align::Left, clip);
        s.text(Point::new(0.0, 0.0), "x", 12.0, Color::rgb(1, 1, 1), Align::Left, Rect::default());
        s.rect(Rect::new(0.0, 0.0, 0.0, 5.0), Color::rgb(1, 1, 1));
        s.rect(clip, Color::rgb(1, 1, 1).alpha(0));
        assert!(s.cmds.is_empty());
        s.outline(clip, Color::rgb(1, 1, 1));
        assert_eq!(s.cmds.len(), 4);
        s.text(Point::new(0.0, 0.0), "shown", 12.0, Color::rgb(1, 1, 1), Align::Left, clip);
        assert_eq!(s.texts().collect::<Vec<_>>(), vec!["shown"]);
    }
}
