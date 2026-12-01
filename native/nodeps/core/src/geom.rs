//! Plain geometry and colour: logical pixels, `f32`, origin at the top left.
//!
//! These exist so that layout can be described without naming a renderer. The
//! egui adapter converts them on the way out; a Direct2D one would do the same.

/// A position in logical pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Point {
    pub x: f32,
    pub y: f32,
}

impl Point {
    pub const fn new(x: f32, y: f32) -> Point {
        Point { x, y }
    }
}

/// An axis-aligned rectangle. A rectangle with no area contains nothing.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect { x, y, w, h }
    }

    pub fn right(self) -> f32 {
        self.x + self.w
    }

    pub fn bottom(self) -> f32 {
        self.y + self.h
    }

    pub fn center_x(self) -> f32 {
        self.x + self.w * 0.5
    }

    pub fn center_y(self) -> f32 {
        self.y + self.h * 0.5
    }

    pub fn is_empty(self) -> bool {
        self.w <= 0.0 || self.h <= 0.0
    }

    /// Half-open on both axes, so two rectangles that share an edge never both
    /// claim the pixel on it — which is what keeps a click from hitting two rows.
    pub fn contains(self, p: Point) -> bool {
        (self.x..self.right()).contains(&p.x) && (self.y..self.bottom()).contains(&p.y)
    }

    /// Shrink by `d` on every side. Never produces a negative size.
    pub fn inset(self, d: f32) -> Rect {
        let w = (self.w - 2.0 * d).max(0.0);
        let h = (self.h - 2.0 * d).max(0.0);
        Rect::new(self.x + d, self.y + d, w, h)
    }

    /// The overlap of two rectangles; empty (zero-sized) when they do not meet.
    pub fn intersect(self, o: Rect) -> Rect {
        let x = self.x.max(o.x);
        let y = self.y.max(o.y);
        let r = self.right().min(o.right());
        let b = self.bottom().min(o.bottom());
        Rect::new(x, y, (r - x).max(0.0), (b - y).max(0.0))
    }
}

/// Straight (non-premultiplied) 8-bit RGBA.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Color {
    pub const fn rgb(r: u8, g: u8, b: u8) -> Color {
        Color { r, g, b, a: 255 }
    }

    /// `0xRRGGBB`, opaque. Written this way so theme tables read like a palette.
    pub const fn hex(v: u32) -> Color {
        Color { r: (v >> 16) as u8, g: (v >> 8) as u8, b: v as u8, a: 255 }
    }

    pub const fn alpha(self, a: u8) -> Color {
        Color { r: self.r, g: self.g, b: self.b, a }
    }

    /// Move `pct` percent of the way from `self` to `to`. Alpha is taken from
    /// `self`: mixing is for deriving a shade, not for fading.
    pub fn mix(self, to: Color, pct: u8) -> Color {
        let t = u32::from(pct.min(100));
        let ch = |a: u8, b: u8| -> u8 {
            let v = u32::from(a) * (100 - t) + u32::from(b) * t;
            ((v + 50) / 100) as u8
        };
        Color { r: ch(self.r, to.r), g: ch(self.g, to.g), b: ch(self.b, to.b), a: self.a }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn containment_is_half_open_so_shared_edges_belong_to_one_rect() {
        let top = Rect::new(0.0, 0.0, 100.0, 26.0);
        let below = Rect::new(0.0, 26.0, 100.0, 26.0);
        let edge = Point::new(10.0, 26.0);
        assert!(!top.contains(edge));
        assert!(below.contains(edge));
        assert!(top.contains(Point::new(0.0, 0.0)));
        assert!(!top.contains(Point::new(100.0, 5.0)));
    }

    #[test]
    fn an_empty_rect_contains_nothing() {
        let r = Rect::new(5.0, 5.0, 0.0, 10.0);
        assert!(r.is_empty());
        assert!(!r.contains(Point::new(5.0, 6.0)));
    }

    #[test]
    fn inset_and_intersect_never_go_negative() {
        let r = Rect::new(0.0, 0.0, 10.0, 4.0).inset(3.0);
        assert_eq!(r, Rect::new(3.0, 3.0, 4.0, 0.0));
        let a = Rect::new(0.0, 0.0, 10.0, 10.0);
        let b = Rect::new(20.0, 20.0, 5.0, 5.0);
        assert!(a.intersect(b).is_empty());
        assert_eq!(a.intersect(Rect::new(5.0, 5.0, 10.0, 10.0)), Rect::new(5.0, 5.0, 5.0, 5.0));
    }

    #[test]
    fn hex_and_mix() {
        let c = Color::hex(0x181b22);
        assert_eq!((c.r, c.g, c.b, c.a), (0x18, 0x1b, 0x22, 255));
        let black = Color::rgb(0, 0, 0);
        let white = Color::rgb(255, 255, 255);
        assert_eq!(black.mix(white, 0), black);
        assert_eq!(black.mix(white, 100), white);
        assert_eq!(black.mix(white, 50), Color::rgb(128, 128, 128));
        assert_eq!(black.alpha(10).mix(white, 100).a, 10, "mix keeps the source alpha");
    }
}
