//! Scene → egui shapes.
//!
//! One shape per drawing command, in order, on a single layer. Nothing here
//! decides where anything goes; the scene already says.

use egui::{Align2, Color32, FontId, Painter, Pos2, Stroke};
use sift_core::geom::{Color, Point, Rect};
use sift_core::scene::{Align, DrawCmd, Scene};

pub fn color(c: Color) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r, c.g, c.b, c.a)
}

pub fn pos(p: Point) -> Pos2 {
    Pos2::new(p.x, p.y)
}

pub fn rect(r: Rect) -> egui::Rect {
    egui::Rect::from_min_size(Pos2::new(r.x, r.y), egui::vec2(r.w, r.h))
}

/// How many commands of each kind a frame drew. For the diagnostics panel and
/// for tests; it is cheaper to count than to guess.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Painted {
    pub rects: usize,
    pub lines: usize,
    pub texts: usize,
}

impl Painted {
    pub fn total(self) -> usize {
        self.rects + self.lines + self.texts
    }
}

/// Draw `scene` with `painter`, back to front.
pub fn paint(painter: &Painter, scene: &Scene<'_>) -> Painted {
    let mut painted = Painted::default();
    // One painter whose clip rectangle is narrowed for each run of text and
    // then restored, rather than a clone of the painter per run.
    let bounds = painter.clip_rect();
    let mut p = painter.clone();
    for cmd in &scene.cmds {
        match cmd {
            DrawCmd::Rect { rect: r, color: c, radius } => {
                p.rect_filled(rect(*r), *radius, color(*c));
                painted.rects += 1;
            }
            DrawCmd::Line { a, b, width, color: c } => {
                p.line_segment([pos(*a), pos(*b)], Stroke::new(*width, color(*c)));
                painted.lines += 1;
            }
            DrawCmd::Text { x, y, text, size, color: c, align, clip } => {
                let anchor = match align {
                    Align::Left => Align2::LEFT_CENTER,
                    Align::Center => Align2::CENTER_CENTER,
                    Align::Right => Align2::RIGHT_CENTER,
                };
                p.set_clip_rect(bounds.intersect(rect(*clip)));
                p.text(Pos2::new(*x, *y), anchor, text.as_ref(), FontId::proportional(*size), color(*c));
                p.set_clip_rect(bounds);
                painted.texts += 1;
            }
        }
    }
    painted
}
