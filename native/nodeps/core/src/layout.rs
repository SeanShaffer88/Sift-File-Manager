//! Where everything goes: from application state to a [`Scene`] and a [`HitMap`].
//!
//! Sift lays out and paints its own interface. This module is all of it — the
//! toolbar, the address bar, the sidebar, the details list, the scrollbar, the
//! status bar, the palette — expressed as rectangles, strokes and text. Nothing
//! here knows which library will rasterise the result, and nothing here changes
//! state: it is handed `&App` and returns data.
//!
//! Two rules it keeps:
//!
//! 1. **Only what is visible is laid out.** The row loop runs over the rows that
//!    intersect the viewport, so a hundred thousand entries cost the same per
//!    frame as a hundred.
//! 2. **No formatting.** Every string drawn already exists in the state; the row
//!    loop borrows it. The only strings built here are names shortened to fit.

use crate::command::Command;
use crate::entry::Kind;
use crate::geom::{Color, Point, Rect};
use crate::scene::{fit, text_width, Align, Hit, HitMap, Scene, TextMeasure};
use crate::state::{App, Level, Load, Mode, CARET_BLINK_MS, LOADING_NOTICE_MS};
use crate::textfield::TextField;
use crate::theme::Theme;
use crate::view::Column;
use std::borrow::Cow;

pub const ROW_H: f32 = 26.0;
pub const TOPBAR_H: f32 = 44.0;
pub const HEADER_H: f32 = 28.0;
pub const STATUS_H: f32 = 26.0;
pub const SIDEBAR_W: f32 = 208.0;
pub const SCROLLBAR_W: f32 = 12.0;
/// Below this window width the sidebar gives its space to the list.
pub const SIDEBAR_MIN_WINDOW: f32 = 560.0;

const PAD: f32 = 10.0;
const MIN_THUMB: f32 = 28.0;
const PALETTE_ROWS: usize = 10;
const WHITE: Color = Color::rgb(255, 255, 255);

/// The fixed regions of the window for a given size.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Metrics {
    pub window: Rect,
    pub topbar: Rect,
    pub sidebar: Rect,
    /// The column headers.
    pub header: Rect,
    /// The scrolling area the rows are drawn in.
    pub rows: Rect,
    /// The scrollbar's track, to the right of the rows.
    pub track: Rect,
    pub status: Rect,
}

impl Metrics {
    /// Carve up a `w` × `h` window. Any size is accepted, including zero and
    /// non-finite ones a window system can report mid-resize; regions that do not
    /// fit come out empty rather than negative.
    pub fn new(w: f32, h: f32) -> Metrics {
        let w = if w.is_finite() { w.max(0.0) } else { 0.0 };
        let h = if h.is_finite() { h.max(0.0) } else { 0.0 };
        let top_h = TOPBAR_H.min(h);
        let status_h = STATUS_H.min(h - top_h);
        let body_h = h - top_h - status_h;
        let side_w = if w >= SIDEBAR_MIN_WINDOW { SIDEBAR_W } else { 0.0 };
        let list_w = w - side_w;
        let head_h = HEADER_H.min(body_h);
        let bar_w = SCROLLBAR_W.min(list_w);
        let rows_y = top_h + head_h;
        let rows_h = body_h - head_h;
        Metrics {
            window: Rect::new(0.0, 0.0, w, h),
            topbar: Rect::new(0.0, 0.0, w, top_h),
            sidebar: Rect::new(0.0, top_h, side_w, body_h),
            header: Rect::new(side_w, top_h, list_w, head_h),
            rows: Rect::new(side_w, rows_y, list_w - bar_w, rows_h),
            track: Rect::new(side_w + list_w - bar_w, rows_y, bar_w, rows_h),
            status: Rect::new(0.0, h - status_h, w, status_h),
        }
    }

    /// Whole rows that fit in the viewport; at least one, so paging always moves.
    pub fn page_rows(&self) -> usize {
        let n = (self.rows.h / ROW_H).floor();
        if n >= 1.0 {
            n as usize
        } else {
            1
        }
    }

    fn content_height(len: usize) -> f64 {
        len as f64 * f64::from(ROW_H)
    }

    /// The furthest the list can scroll. `f64`, because a folder of a million
    /// rows is 26 million pixels tall and `f32` stops counting whole pixels at
    /// about 16.7 million.
    pub fn max_scroll(&self, len: usize) -> f64 {
        (Metrics::content_height(len) - f64::from(self.rows.h)).max(0.0)
    }

    /// The width of each column, in the order of [`Column::ALL`].
    ///
    /// Each gets its share of the row. Where that share would be too narrow
    /// for what the size, the date or the kind has to show, those three are
    /// brought up to the least they need, and the difference comes out of the
    /// tags first and then out of the name. In a window that is half a screen
    /// wide the size's share is narrower than `118 MB`, which used to be drawn
    /// with its first digit cut off.
    fn column_widths(&self) -> [f32; 5] {
        let inner_w = (self.rows.w - 2.0 * PAD).max(0.0);
        let shares = Column::ALL.map(|c| inner_w * c.fraction());
        let mut widths = shares;
        let mut short = 0.0f32;
        for (width, column) in widths.iter_mut().zip(Column::ALL) {
            let least = column.min_width();
            if matches!(column, Column::Size | Column::Modified | Column::Kind) && *width < least {
                short += least - *width;
                *width = least;
            }
        }
        for giver in [Column::Tags, Column::Name] {
            for (width, column) in widths.iter_mut().zip(Column::ALL) {
                if column == giver {
                    let give = (*width - column.min_width()).max(0.0).min(short);
                    *width -= give;
                    short -= give;
                }
            }
        }
        if short > 0.0 {
            // Narrower than the least of everything put together, which no
            // window Sift opens is. The shares stand, and things are cut.
            return shares;
        }
        widths
    }

    /// The horizontal extent of a column, spanning the rows area vertically.
    pub fn column(&self, col: Column) -> Rect {
        let widths = self.column_widths();
        let mut x = self.rows.x + PAD;
        for (w, c) in widths.into_iter().zip(Column::ALL) {
            if c == col {
                return Rect::new(x, self.rows.y, w, self.rows.h);
            }
            x += w;
        }
        Rect::default()
    }

    /// The scrollbar thumb, or `None` when everything fits and there is nothing
    /// to scroll.
    pub fn thumb(&self, len: usize, scroll: f64) -> Option<Rect> {
        let max = self.max_scroll(len);
        if max <= 0.0 || self.track.is_empty() {
            return None;
        }
        let ratio = (f64::from(self.rows.h) / Metrics::content_height(len)) as f32;
        let h = (self.track.h * ratio).max(MIN_THUMB).min(self.track.h);
        let travel = self.track.h - h;
        let t = (scroll / max).clamp(0.0, 1.0) as f32;
        Some(Rect::new(self.track.x + 2.0, self.track.y + travel * t, (self.track.w - 4.0).max(0.0), h))
    }

    /// The scroll offset that puts the thumb's top edge at `top`.
    pub fn scroll_for_thumb(&self, top: f32, len: usize) -> f64 {
        let Some(thumb) = self.thumb(len, 0.0) else {
            return 0.0;
        };
        let travel = self.track.h - thumb.h;
        if travel <= 0.0 {
            return 0.0;
        }
        let t = ((top - self.track.y) / travel).clamp(0.0, 1.0);
        f64::from(t) * self.max_scroll(len)
    }
}

/// Things that vary per frame without being application state.
#[derive(Debug, Clone, Copy, Default)]
pub struct Frame<'a> {
    /// A frame-time summary for the diagnostics panel, already formatted.
    pub perf_line: &'a str,
}

/// Lay out one frame.
pub fn build<'a>(
    app: &'a App,
    theme: &Theme,
    measure: &mut dyn TextMeasure,
    frame: &Frame<'a>,
) -> (Scene<'a>, HitMap) {
    let palette_open = matches!(app.mode, Mode::Palette(_));
    let menu_open = matches!(app.mode, Mode::Menu(_));
    let dragging = matches!(app.mode, Mode::Drag(_));
    let mut p = Painter {
        app,
        t: theme,
        tm: measure,
        m: app.metrics(),
        scene: Scene::default(),
        hits: HitMap::default(),
        // While the palette or a menu is up, nothing beneath it reacts to the
        // pointer. During a drag nothing does either: the one thing lit then
        // is the folder that would take what is being dragged.
        pointer: if palette_open || menu_open || dragging { None } else { app.pointer },
        caret_on: app.now_ms.div_euclid(CARET_BLINK_MS) & 1 == 0,
    };
    p.scene.rect(p.m.window, theme.surface);
    p.rows();
    p.header();
    p.scrollbar();
    p.sidebar();
    p.topbar();
    p.status();
    if app.show_diag {
        p.diagnostics(frame);
    }
    if palette_open {
        p.pointer = app.pointer;
        p.palette();
    }
    if menu_open {
        p.menu();
    }
    p.incoming();
    if dragging {
        p.drag();
    }
    (p.scene, p.hits)
}

struct Painter<'a, 's> {
    app: &'a App,
    t: &'s Theme,
    tm: &'s mut dyn TextMeasure,
    m: Metrics,
    scene: Scene<'a>,
    hits: HitMap,
    pointer: Option<Point>,
    caret_on: bool,
}

impl<'a> Painter<'a, '_> {
    fn hover(&self, r: Rect) -> bool {
        self.pointer.is_some_and(|p| r.contains(p))
    }

    /// A rounded rectangle cut to `clip` — rows scroll under the header, so
    /// anything drawn in one has to stop at the edge of the rows area.
    fn clipped(&mut self, r: Rect, color: Color, radius: f32, clip: Rect) {
        self.scene.rounded(r.intersect(clip), color, radius);
    }

    fn chevron(&mut self, a: Point, mid: Point, b: Point, color: Color) {
        self.scene.line(a, mid, 1.6, color);
        self.scene.line(mid, b, 1.6, color);
    }

    // ---- the list --------------------------------------------------------

    fn rows(&mut self) {
        let (app, t, m) = (self.app, self.t, self.m);
        if m.rows.is_empty() {
            return;
        }
        let len = app.model.len();
        if len == 0 {
            self.empty_state();
            return;
        }
        let row_h = f64::from(ROW_H);
        let first = (app.scroll / row_h).floor().max(0.0) as usize;
        let visible = (m.rows.h / ROW_H).ceil() as usize + 1;
        let last = first.saturating_add(visible).min(len);
        let lead = app.selection.lead();
        let (c_name, c_size, c_mod, c_kind, c_tags) = (
            m.column(Column::Name),
            m.column(Column::Size),
            m.column(Column::Modified),
            m.column(Column::Kind),
            m.column(Column::Tags),
        );

        for pos in first..last {
            let Some(row) = app.model.row(pos) else {
                continue;
            };
            let y = m.rows.y + (pos as f64 * row_h - app.scroll) as f32;
            let full = Rect::new(m.rows.x, y, m.rows.w, ROW_H);
            let r = full.intersect(m.rows);
            if r.is_empty() {
                continue;
            }
            let selected = app.selection.contains(pos);
            let mut bg = if selected {
                t.selected
            } else if let Some(f) = row.folder {
                t.surface.mix(f.color, f.tint)
            } else if pos % 2 == 1 {
                t.surface_alt
            } else {
                t.surface
            };
            if !selected && self.hover(r) {
                bg = bg.mix(t.text, 6);
            }
            self.scene.rect(r, bg);
            if lead == Some(pos) {
                // The keyboard focus, visible even when the row is not selected.
                self.clipped(Rect::new(full.x, y, 2.0, ROW_H), t.accent, 0.0, m.rows);
            }
            self.hits.push(r, Hit::Row(pos));

            let cy = full.center_y();
            let icon_color = match (row.kind, row.folder) {
                (Kind::Dir, Some(f)) => f.color,
                (kind, _) => t.kind(kind),
            };
            self.icon(row.kind, c_name.x, cy, icon_color, bg, m.rows);

            let name_x = c_name.x + 24.0;
            let renaming = match &app.mode {
                Mode::Rename(rename) if rename.pos == pos => Some(&rename.field),
                _ => None,
            };
            if let Some(field) = renaming {
                // The name is typed over where it stands: a field the width of
                // the name column, drawn over the row and clipped with it.
                let cell = Rect::new(name_x - 6.0, y + 2.0, (c_name.right() - 4.0 - (name_x - 6.0)).max(0.0), ROW_H - 4.0);
                let shown = cell.intersect(m.rows);
                if !shown.is_empty() {
                    self.clipped(cell, t.field, 4.0, m.rows);
                    if shown == cell {
                        self.scene.outline(cell, t.accent);
                        let inner = Rect::new(cell.x + 6.0, cell.y, (cell.w - 12.0).max(0.0), cell.h);
                        self.field(inner, field, 13.0, "");
                    }
                    self.hits.push(shown, Hit::RenameBox);
                }
            } else {
                let name = fit(self.tm, &row.name, 13.0, c_name.right() - 8.0 - name_x);
                self.scene.text(Point::new(name_x, cy), name, 13.0, t.text, Align::Left, c_name.intersect(r));
            }
            self.scene.text(
                Point::new(c_size.right() - 8.0, cy),
                row.size_text.as_str(),
                12.0,
                t.text_dim,
                Align::Right,
                c_size.intersect(r),
            );
            self.scene.text(
                Point::new(c_mod.x + 8.0, cy),
                row.age_text.as_str(),
                12.0,
                t.text_dim,
                Align::Left,
                c_mod.intersect(r),
            );
            self.scene.text(
                Point::new(c_kind.x + 8.0, cy),
                row.kind_text,
                12.0,
                t.text_dim,
                Align::Left,
                c_kind.intersect(r),
            );

            // Tag chips: a wash of the tag's colour behind its name.
            let mut cx = c_tags.x + 8.0;
            let mut drawn = 0usize;
            for (label, color) in &row.tags {
                let w = text_width(self.tm, label, 10.5) + 12.0;
                if cx + w > c_tags.right() - 4.0 {
                    break;
                }
                let chip = Rect::new(cx, cy - 8.0, w, 16.0);
                self.clipped(chip, color.alpha(64), 4.0, m.rows);
                self.scene.text(
                    Point::new(cx + 6.0, cy),
                    label.as_str(),
                    10.5,
                    color.mix(WHITE, 40),
                    Align::Left,
                    chip.intersect(r),
                );
                cx += w + 4.0;
                drawn += 1;
            }
            if let Some(more) = more_label(row.tag_total.saturating_sub(drawn)) {
                self.scene.text(Point::new(cx + 2.0, cy), more, 10.5, t.text_faint, Align::Left, c_tags.intersect(r));
            }
        }
    }

    /// A 16-pixel icon built from rectangles: a tabbed folder, or a page.
    fn icon(&mut self, kind: Kind, x: f32, cy: f32, color: Color, bg: Color, clip: Rect) {
        if kind == Kind::Dir {
            self.clipped(Rect::new(x, cy - 6.5, 7.0, 4.0), color, 1.5, clip);
            self.clipped(Rect::new(x, cy - 4.0, 16.0, 10.5), color, 2.0, clip);
        } else {
            self.clipped(Rect::new(x + 2.0, cy - 7.0, 12.0, 14.0), color, 2.0, clip);
            // Two ruled lines in the row's own colour, so it reads as a page.
            self.clipped(Rect::new(x + 4.5, cy - 2.5, 7.0, 1.5), bg, 0.0, clip);
            self.clipped(Rect::new(x + 4.5, cy + 1.0, 7.0, 1.5), bg, 0.0, clip);
        }
    }

    /// What the list area says when there are no rows to show.
    fn empty_state(&mut self) {
        let (app, t, m) = (self.app, self.t, self.m);
        let (title, detail): (&'a str, &'a str) = match &app.load {
            Load::Failed { .. } => (app.failure.as_str(), app.failure_hint),
            Load::Loading { since_ms, .. } => {
                if app.now_ms - since_ms >= LOADING_NOTICE_MS {
                    ("Loading\u{2026}", "")
                } else {
                    ("", "")
                }
            }
            Load::Idle => {
                let totals = app.model.data.totals;
                if !app.filter().is_empty() {
                    ("Nothing here matches the filter", "Press Esc to clear it")
                } else if totals.hidden > 0 && !app.model.show_hidden {
                    ("Everything in this folder is hidden", "Press Ctrl+H to show hidden items")
                } else {
                    ("This folder is empty", "")
                }
            }
        };
        let c = Point::new(m.rows.center_x(), m.rows.center_y());
        let width = (m.rows.w - 48.0).max(0.0);
        let title = fit(self.tm, title, 14.0, width);
        let color = if matches!(app.load, Load::Failed { .. }) { t.error } else { t.text_dim };
        self.scene.text(Point::new(c.x, c.y - 10.0), title, 14.0, color, Align::Center, m.rows);
        let detail = fit(self.tm, detail, 12.0, width);
        self.scene.text(Point::new(c.x, c.y + 12.0), detail, 12.0, t.text_faint, Align::Center, m.rows);
    }

    fn header(&mut self) {
        let (app, t, m) = (self.app, self.t, self.m);
        if m.header.is_empty() {
            return;
        }
        self.scene.rect(m.header, t.chrome);
        let cy = m.header.center_y();
        let sort = app.sort();
        for col in Column::ALL {
            let c = m.column(col);
            let r = Rect::new(c.x, m.header.y, c.w, m.header.h);
            if self.hover(r) {
                self.scene.rect(r, t.hover);
            }
            let active = sort.key == col.sort_key();
            let color = if active { t.text_dim } else { t.text_faint };
            let label = col.label();
            let label_w = text_width(self.tm, label, 11.5);
            // Size is right-aligned like its values; the arrow sits on the inside.
            let (text_x, align, arrow_x) = if col == Column::Size {
                (r.right() - 8.0, Align::Right, r.right() - 8.0 - label_w - 10.0)
            } else {
                (r.x + 8.0, Align::Left, r.x + 8.0 + label_w + 10.0)
            };
            self.scene.text(Point::new(text_x, cy), label, 11.5, color, align, r);
            if active && arrow_x > r.x && arrow_x < r.right() {
                // Ascending points up.
                let dy = if sort.asc { 1.5 } else { -1.5 };
                self.chevron(
                    Point::new(arrow_x - 3.5, cy + dy),
                    Point::new(arrow_x, cy - dy),
                    Point::new(arrow_x + 3.5, cy + dy),
                    color,
                );
            }
            self.hits.push(r, Hit::Header(col.sort_key()));
        }
        self.scene.rect(Rect::new(m.header.x, m.header.bottom() - 1.0, m.header.w, 1.0), t.border);
    }

    fn scrollbar(&mut self) {
        let (app, t, m) = (self.app, self.t, self.m);
        if m.track.is_empty() {
            return;
        }
        self.scene.rect(m.track, t.surface);
        let Some(thumb) = m.thumb(app.model.len(), app.scroll) else {
            return;
        };
        self.hits.push(m.track, Hit::ScrollTrack);
        let hot = app.dragging_thumb.is_some() || self.hover(thumb);
        let color = if hot { t.text_faint } else { t.text_faint.alpha(110) };
        self.scene.rounded(thumb, color, thumb.w * 0.5);
        self.hits.push(thumb, Hit::ScrollThumb);
    }

    // ---- chrome ----------------------------------------------------------

    fn sidebar(&mut self) {
        let (app, t, m) = (self.app, self.t, self.m);
        let s = m.sidebar;
        if s.is_empty() {
            return;
        }
        self.scene.rect(s, t.chrome);
        self.scene.rect(Rect::new(s.right() - 1.0, s.y, 1.0, s.h), t.border);

        let mut y = s.y + 12.0;
        self.scene.text(Point::new(s.x + 14.0, y + 6.0), "PLACES", 10.5, t.text_faint, Align::Left, s);
        y += 20.0;
        for (i, place) in app.places.iter().enumerate() {
            let r = Rect::new(s.x + 6.0, y, s.w - 13.0, 28.0);
            if r.bottom() > s.bottom() {
                break;
            }
            let here = place.path == app.dir();
            if here {
                self.scene.rounded(r, t.selected, 5.0);
            } else if self.hover(r) {
                self.scene.rounded(r, t.hover, 5.0);
            }
            let cy = r.center_y();
            let tint = if here { t.accent } else { t.text_faint };
            self.icon(Kind::Dir, r.x + 8.0, cy, tint, t.chrome, s);
            let label = fit(self.tm, &place.label, 12.5, r.w - 40.0);
            let color = if here { t.text } else { t.text_dim };
            self.scene.text(Point::new(r.x + 32.0, cy), label, 12.5, color, Align::Left, r);
            self.hits.push(r, Hit::Place(i));
            y += 30.0;
        }

        if app.tag_lines.is_empty() {
            return;
        }
        y += 14.0;
        if y + 20.0 > s.bottom() {
            return;
        }
        self.scene.text(Point::new(s.x + 14.0, y + 6.0), "TAGS", 10.5, t.text_faint, Align::Left, s);
        y += 20.0;
        for line in &app.tag_lines {
            let r = Rect::new(s.x + 6.0, y, s.w - 13.0, 24.0);
            if r.bottom() > s.bottom() {
                break;
            }
            let cy = r.center_y();
            self.scene.rounded(Rect::new(r.x + 10.0, cy - 4.0, 8.0, 8.0), line.color, 4.0);
            let label = fit(self.tm, &line.leaf, 12.0, r.w - 64.0);
            self.scene.text(Point::new(r.x + 28.0, cy), label, 12.0, t.text_dim, Align::Left, r);
            self.scene.text(
                Point::new(r.right() - 8.0, cy),
                line.count.as_str(),
                11.0,
                t.text_faint,
                Align::Right,
                r,
            );
            y += 24.0;
        }
    }

    fn topbar(&mut self) {
        let (app, t, m) = (self.app, self.t, self.m);
        let b = m.topbar;
        if b.is_empty() {
            return;
        }
        self.scene.rect(b, t.chrome);
        self.scene.rect(Rect::new(b.x, b.bottom() - 1.0, b.w, 1.0), t.border);
        let cy = b.center_y();

        let mut x = 8.0;
        for cmd in [Command::GoBack, Command::GoForward, Command::GoUp, Command::Refresh] {
            let r = Rect::new(x, cy - 14.0, 28.0, 28.0);
            let enabled = app.can(cmd);
            if enabled && self.hover(r) {
                self.scene.rounded(r, t.hover, 5.0);
            }
            let color = if enabled { t.text_dim } else { t.text_faint.mix(t.chrome, 60) };
            self.nav_icon(cmd, Point::new(r.center_x(), cy), color);
            self.hits.push(r, Hit::Button(cmd));
            x += 32.0;
        }

        let filter_w = (b.w * 0.22).clamp(140.0, 240.0);
        let filter = Rect::new(b.right() - filter_w - 10.0, cy - 14.0, filter_w, 28.0);
        let addr_x = x + 6.0;
        let addr = Rect::new(addr_x, cy - 14.0, (filter.x - 10.0 - addr_x).max(0.0), 28.0);
        self.address(addr);
        if filter.x > addr_x {
            self.filter_box(filter);
        }
    }

    fn nav_icon(&mut self, cmd: Command, c: Point, color: Color) {
        match cmd {
            Command::GoBack => self.chevron(
                Point::new(c.x + 2.5, c.y - 5.0),
                Point::new(c.x - 2.5, c.y),
                Point::new(c.x + 2.5, c.y + 5.0),
                color,
            ),
            Command::GoForward => self.chevron(
                Point::new(c.x - 2.5, c.y - 5.0),
                Point::new(c.x + 2.5, c.y),
                Point::new(c.x - 2.5, c.y + 5.0),
                color,
            ),
            Command::GoUp => self.chevron(
                Point::new(c.x - 5.0, c.y + 2.5),
                Point::new(c.x, c.y - 2.5),
                Point::new(c.x + 5.0, c.y + 2.5),
                color,
            ),
            _ => {
                // Refresh: three quarters of a circle and an arrow head.
                const R: f32 = 5.5;
                const STEPS: usize = 9;
                let at = |k: usize| -> Point {
                    let a = (-50.0 + 270.0 * k as f32 / STEPS as f32).to_radians();
                    Point::new(c.x + R * a.cos(), c.y + R * a.sin())
                };
                for k in 0..STEPS {
                    self.scene.line(at(k), at(k + 1), 1.6, color);
                }
                let tip = at(0);
                self.scene.line(tip, Point::new(tip.x + 0.5, tip.y - 4.0), 1.6, color);
                self.scene.line(tip, Point::new(tip.x - 4.0, tip.y - 0.5), 1.6, color);
            }
        }
    }

    /// The address bar: crumbs to click, or a field to type in.
    fn address(&mut self, addr: Rect) {
        let (app, t) = (self.app, self.t);
        if addr.is_empty() {
            return;
        }
        self.scene.rounded(addr, t.field, 6.0);
        self.hits.push(addr, Hit::PathBar);
        let cy = addr.center_y();

        if let Mode::EditPath(field) = &app.mode {
            self.scene.outline(addr, t.accent);
            self.field(Rect::new(addr.x + 10.0, addr.y, (addr.w - 20.0).max(0.0), addr.h), field, 13.0, "");
            return;
        }

        const SEP: f32 = 14.0;
        let inner = Rect::new(addr.x + 4.0, addr.y + 3.0, (addr.w - 8.0).max(0.0), addr.h - 6.0);
        let crumbs = &app.crumbs;
        let mut widths = Vec::with_capacity(crumbs.len());
        for c in crumbs {
            widths.push(text_width(self.tm, &c.label, 13.0) + 16.0);
        }
        // Keep the deepest crumbs when the trail is too long: where you are
        // matters more than where the drive starts.
        let mut start = 0usize;
        // Width of the trail from crumb `from` on, including the "…" that stands
        // in for whatever was dropped before it.
        let needed = |from: usize| -> f32 {
            let n = widths.len() - from;
            let marker = if from > 0 { 22.0 } else { 0.0 };
            widths[from..].iter().sum::<f32>() + SEP * n.saturating_sub(1) as f32 + marker
        };
        while start + 1 < widths.len() && needed(start) > inner.w {
            start += 1;
        }

        let mut x = inner.x;
        if start > 0 {
            self.scene.text(Point::new(x + 6.0, cy), "\u{2026}", 13.0, t.text_faint, Align::Left, inner);
            x += 22.0;
        }
        for (i, crumb) in crumbs.iter().enumerate().skip(start) {
            let last = i + 1 == crumbs.len();
            let room = (inner.right() - x).max(0.0);
            let w = widths[i].min(room);
            let r = Rect::new(x, inner.y, w, inner.h);
            if r.is_empty() {
                break;
            }
            if self.hover(r) {
                self.scene.rounded(r, t.hover, 4.0);
            }
            // A crumb with its whole width is drawn as it is named: the width
            // was made from the label, so there is nothing to fit. Fitting it
            // anyway, to the width less its padding, loses labels: in floating
            // point (label + 16) - 16 can come back a hair under label, and a
            // label that is a hair too wide is cut short — or, when it is as
            // short as "C:\", dropped. Only a crumb the end of the bar has cut
            // short is fitted, to the room it really has.
            let label = if widths[i] <= room {
                Cow::Borrowed(crumb.label.as_str())
            } else {
                fit(self.tm, &crumb.label, 13.0, w - 16.0)
            };
            let color = if last { t.text } else { t.text_dim };
            self.scene.text(Point::new(x + 8.0, cy), label, 13.0, color, Align::Left, r);
            self.hits.push(r, Hit::Crumb(i));
            x += w;
            if !last && x + SEP <= inner.right() {
                let mid = x + SEP * 0.5;
                self.chevron(
                    Point::new(mid - 1.5, cy - 3.5),
                    Point::new(mid + 2.0, cy),
                    Point::new(mid - 1.5, cy + 3.5),
                    t.text_faint,
                );
            }
            x += SEP;
        }
    }

    fn filter_box(&mut self, r: Rect) {
        let (app, t) = (self.app, self.t);
        self.scene.rounded(r, t.field, 6.0);
        self.hits.push(r, Hit::FilterBox);
        let cy = r.center_y();
        // A funnel: three strokes, each shorter than the one above.
        let ix = r.x + 15.0;
        for (dy, half) in [(-4.0f32, 5.5f32), (0.0, 3.5), (4.0, 1.5)] {
            self.scene.line(Point::new(ix - half, cy + dy), Point::new(ix + half, cy + dy), 1.5, t.text_faint);
        }
        let inner = Rect::new(r.x + 28.0, r.y, (r.w - 36.0).max(0.0), r.h);
        match &app.mode {
            Mode::Filter(field) => {
                self.scene.outline(r, t.accent);
                self.field(inner, field, 12.5, "Filter");
            }
            _ => {
                let applied = app.filter();
                if applied.is_empty() {
                    self.scene.text(Point::new(inner.x, cy), "Filter", 12.5, t.text_faint, Align::Left, inner);
                    self.scene.text(
                        Point::new(inner.right(), cy),
                        "Ctrl+F",
                        11.0,
                        t.text_faint.mix(t.field, 35),
                        Align::Right,
                        inner,
                    );
                } else {
                    let shown = fit(self.tm, applied, 12.5, inner.w);
                    self.scene.text(Point::new(inner.x, cy), shown, 12.5, t.text, Align::Left, inner);
                }
            }
        }
    }

    /// A focused text field: selection, text, caret. Long text scrolls so the
    /// caret stays in view.
    fn field(&mut self, inner: Rect, field: &'a TextField, size: f32, placeholder: &'static str) {
        let t = self.t;
        if inner.is_empty() {
            return;
        }
        let text = field.text();
        let cy = inner.center_y();
        let caret = text_width(self.tm, &text[..field.cursor()], size);
        let shift = (caret - (inner.w - 2.0)).max(0.0);
        let x0 = inner.x - shift;
        if let Some((a, b)) = field.selection() {
            let xa = x0 + text_width(self.tm, &text[..a], size);
            let xb = x0 + text_width(self.tm, &text[..b], size);
            let band = Rect::new(xa, inner.y + 5.0, xb - xa, inner.h - 10.0).intersect(inner);
            self.scene.rounded(band, t.accent.alpha(90), 2.0);
        }
        if text.is_empty() {
            self.scene.text(Point::new(inner.x, cy), placeholder, size, t.text_faint, Align::Left, inner);
        } else {
            self.scene.text(Point::new(x0, cy), text, size, t.text, Align::Left, inner);
        }
        if self.caret_on {
            let bar = Rect::new(x0 + caret, inner.y + 6.0, 1.5, inner.h - 12.0);
            self.scene.rect(bar, t.text);
        }
    }

    fn status(&mut self) {
        let (app, t, m) = (self.app, self.t, self.m);
        let s = m.status;
        if s.is_empty() {
            return;
        }
        self.scene.rect(s, t.chrome);
        self.scene.rect(Rect::new(s.x, s.y, s.w, 1.0), t.border);
        let cy = s.center_y();
        let left = Rect::new(s.x, s.y, s.w * 0.6, s.h);
        let right = Rect::new(s.x + s.w * 0.6, s.y, s.w * 0.4, s.h);

        let loading = match &app.load {
            Load::Loading { since_ms, .. } => app.now_ms - since_ms >= LOADING_NOTICE_MS,
            _ => false,
        };
        // A message wins the space for as long as it lasts; under it is the
        // operation that is running; under that, where things stand.
        let (text, color): (&'a str, Color) = match (&app.status, &app.activity) {
            (Some(st), _) => (
                st.text.as_str(),
                match st.level {
                    Level::Info => t.text_dim,
                    Level::Warn => t.warn,
                    Level::Error => t.error,
                },
            ),
            (None, Some(activity)) => (activity.text.as_str(), t.text),
            (None, None) if loading => ("Loading\u{2026}", t.text_dim),
            (None, None) => (app.backend.as_str(), t.text_faint),
        };
        let mut edge = s.right() - 12.0;
        if let Some(activity) = &app.activity {
            // How far along it is, as a line along the top of the bar. Whole
            // width while that is not known, so that it is at least seen.
            let part = activity.fraction.unwrap_or(1.0).clamp(0.0, 1.0);
            let line = if activity.fraction.is_some() { t.accent } else { t.accent.alpha(90) };
            self.scene.rect(Rect::new(s.x, s.y, s.w * part, 2.0), line);
            if app.can(Command::StopOperation) {
                // A button for it, there for as long as it can be stopped,
                // whatever the text beside it is saying at the moment.
                const LABEL: &str = "Stop";
                let w = text_width(self.tm, LABEL, 11.5) + 18.0;
                let button = Rect::new(s.right() - 8.0 - w, s.y + 4.0, w, (s.h - 7.0).max(0.0));
                if button.x > right.x && !button.is_empty() {
                    let fill = if self.hover(button) { t.hover } else { t.field };
                    self.scene.rounded(button, fill, 4.0);
                    self.scene.text(Point::new(button.center_x(), cy), LABEL, 11.5, t.text, Align::Center, button);
                    self.hits.push(button, Hit::Button(Command::StopOperation));
                    edge = button.x - 10.0;
                }
            }
        }
        // What is said normally sits in the right of the bar, beside the
        // counts. Something too long for that is given the whole bar and the
        // counts give way: a sentence cut off before it has said what went
        // wrong is worth less than knowing how many files there are.
        let beside = edge - right.x - 12.0;
        let whole = edge - s.x - 12.0;
        let roomy = text_width(self.tm, text, 11.5) > beside;
        if !roomy {
            let mut x = s.x + 12.0;
            self.scene.text(Point::new(x, cy), app.summary.as_str(), 11.5, t.text_dim, Align::Left, left);
            if !app.selection_summary.is_empty() {
                x += text_width(self.tm, &app.summary, 11.5) + 14.0;
                self.scene.text(Point::new(x, cy), app.selection_summary.as_str(), 11.5, t.text, Align::Left, left);
            }
        }
        let (room, clip) = if roomy { (whole, s) } else { (beside, right) };
        let text = fit(self.tm, text, 11.5, room);
        self.scene.text(Point::new(edge, cy), text, 11.5, color, Align::Right, clip);
    }

    /// The last few log records and the frame-time line, over the list.
    fn diagnostics(&mut self, frame: &Frame<'a>) {
        let (app, t, m) = (self.app, self.t, self.m);
        const LINES: usize = 12;
        const LINE_H: f32 = 16.0;
        let w = (m.rows.w - 24.0).min(640.0);
        let shown = app.log.len().min(LINES);
        let h = LINE_H * (shown as f32 + 1.0) + 20.0;
        if w < 120.0 || h > m.rows.h {
            return;
        }
        let panel = Rect::new(m.rows.right() - w - 12.0, m.rows.bottom() - h - 12.0, w, h);
        self.scene.rounded(panel, t.overlay, 6.0);
        self.scene.outline(panel, t.border);
        let inner = panel.inset(10.0);
        let mut y = inner.y + LINE_H * 0.5;
        let perf = if frame.perf_line.is_empty() { "no frame samples yet" } else { frame.perf_line };
        self.scene.text(Point::new(inner.x, y), perf, 11.5, t.text_dim, Align::Left, inner);
        let skip = app.log.len() - shown;
        for rec in app.log.iter().skip(skip) {
            y += LINE_H;
            let color = if rec.kind == "error" { t.error } else { t.text_faint };
            self.scene.text(Point::new(inner.x, y), rec.line.as_str(), 11.0, color, Align::Left, inner);
        }
    }

    /// The right-click menu: a panel with its corner at the pointer, a row for
    /// each entry, and beside each the key that does the same.
    fn menu(&mut self) {
        const ENTRY_H: f32 = 26.0;
        const RULE_H: f32 = 9.0;
        // Between the panel's edge and its entries, and between an entry's edge
        // and its text.
        const EDGE: f32 = 4.0;
        const INSET: f32 = 12.0;
        const SIZE: f32 = 12.5;
        const KEY_SIZE: f32 = 11.5;
        // Between the widest title and the widest key.
        const GAP: f32 = 28.0;

        let (app, t, m) = (self.app, self.t, self.m);
        let Mode::Menu(menu) = &app.mode else {
            return;
        };
        // As wide as its widest title and its widest key side by side, so no
        // title is cut short for the sake of a key on another row.
        let (mut titles, mut keys): (f32, f32) = (0.0, 0.0);
        for item in &menu.items {
            titles = titles.max(text_width(self.tm, &item.label, SIZE));
            keys = keys.max(text_width(self.tm, &item.chord, KEY_SIZE));
        }
        let wanted = titles + if keys > 0.0 { GAP + keys } else { 0.0 } + 2.0 * (EDGE + INSET);
        let w = wanted.max(168.0).min((m.window.w - 8.0).max(0.0));
        let rules = menu.items.iter().skip(1).filter(|item| item.rule_above).count();
        let h = menu.items.len() as f32 * ENTRY_H + rules as f32 * RULE_H + 2.0 * EDGE;

        // Below and to the right of the pointer where there is room. Where
        // there is not, above it or to its left, as a menu on Windows goes:
        // a corner of it stays at the pointer, so the pointer is never left
        // over an entry it did not choose. Only in a window too small for
        // either is it then moved back inside, under the pointer, because an
        // entry that is off the window cannot be chosen at all.
        let (px, py) = (menu.at.0 as f32, menu.at.1 as f32);
        let x = if px + w <= m.window.right() - 4.0 { px } else { px - w };
        let y = if py + h <= m.window.bottom() - 4.0 { py } else { py - h };
        let x = x.min(m.window.right() - 4.0 - w).max(4.0);
        let y = y.min(m.window.bottom() - 4.0 - h).max(4.0);
        let panel = Rect::new(x, y, w, h);
        if panel.is_empty() {
            return;
        }
        self.scene.rounded(panel, t.overlay, 6.0);
        self.scene.outline(panel, t.border);
        self.hits.push(panel, Hit::MenuPanel);

        let mut top = y + EDGE;
        for (k, item) in menu.items.iter().enumerate() {
            if item.rule_above && k > 0 {
                let rule = Rect::new(x + EDGE + 4.0, top + (RULE_H - 1.0) * 0.5, w - 2.0 * (EDGE + 4.0), 1.0);
                self.scene.rect(rule, t.border);
                top += RULE_H;
            }
            let r = Rect::new(x + EDGE, top, w - 2.0 * EDGE, ENTRY_H);
            top += ENTRY_H;
            let can = app.can(item.command);
            if can && menu.highlight == Some(k) {
                self.scene.rounded(r, t.selected, 4.0);
            }
            let cy = r.center_y();
            let color = if can { t.text } else { t.text_faint };
            self.scene.text(Point::new(r.x + INSET, cy), item.label.as_str(), SIZE, color, Align::Left, r);
            if !item.chord.is_empty() {
                self.scene.text(
                    Point::new(r.right() - INSET, cy),
                    item.chord.as_str(),
                    KEY_SIZE,
                    t.text_faint,
                    Align::Right,
                    r,
                );
            }
            self.hits.push(r, Hit::MenuItem(k));
        }
    }

    /// A drag: the folder that would take what is being dragged, lit, and a
    /// label at the pointer saying what letting go would do.
    ///
    /// It is drawn last, from the finished hit map, so that what is lit is
    /// exactly what a release at this point would be given. Nothing here goes
    /// into the hit map: the label is not something to drop on.
    fn drag(&mut self) {
        const SIZE: f32 = 12.0;
        const H: f32 = 24.0;
        let (app, t, m) = (self.app, self.t, self.m);
        let Some(p) = app.pointer else {
            return;
        };
        let hit = self.hits.at(p);
        let target = app.drop_target(hit);
        if let (Some(_), Some(r)) = (&target, hit.and_then(|h| self.hits.rect_of(h))) {
            self.scene.rounded(r, t.accent.alpha(48), 4.0);
            self.scene.outline(r, t.accent);
        }
        let Some(text) = app.drag_label(target.as_ref()) else {
            return;
        };
        let w = (text_width(self.tm, &text, SIZE) + 20.0).min((m.window.w - 8.0).max(0.0));
        // Below and to the right of the pointer, clear of the arrow. Where
        // there is no room it goes to the other side, and in a window too
        // small for that it is moved back inside.
        let x = if p.x + 14.0 + w <= m.window.right() - 4.0 { p.x + 14.0 } else { p.x - 10.0 - w };
        let y = if p.y + 18.0 + H <= m.window.bottom() - 4.0 { p.y + 18.0 } else { p.y - 10.0 - H };
        let x = x.min(m.window.right() - 4.0 - w).max(4.0);
        let y = y.min(m.window.bottom() - 4.0 - H).max(4.0);
        let chip = Rect::new(x, y, w, H);
        if chip.is_empty() {
            return;
        }
        self.scene.rounded(chip, t.overlay, 5.0);
        self.scene.outline(chip, if target.is_some() { t.accent } else { t.border });
        let color = if target.is_some() { t.text } else { t.text_dim };
        let inner = Rect::new(chip.x + 10.0, chip.y, (chip.w - 20.0).max(0.0), chip.h);
        let text = fit(self.tm, &text, SIZE, inner.w).into_owned();
        self.scene.text(Point::new(inner.x, chip.center_y()), text, SIZE, color, Align::Left, chip);
    }

    /// Files from another program are held over the window: the list is
    /// outlined, and a line across the bottom of it says what letting go of
    /// them would do.
    fn incoming(&mut self) {
        const SIZE: f32 = 12.5;
        let (app, t, m) = (self.app, self.t, self.m);
        let Some(text) = app.incoming_hint() else {
            return;
        };
        let rows = m.rows;
        if rows.is_empty() {
            return;
        }
        self.scene.outline(rows, t.accent);
        self.scene.outline(Rect::new(rows.x + 1.0, rows.y + 1.0, rows.w - 2.0, rows.h - 2.0), t.accent);
        let w = (text_width(self.tm, &text, SIZE) + 28.0).min((rows.w - 16.0).max(0.0));
        let chip = Rect::new(rows.center_x() - w * 0.5, rows.bottom() - 44.0, w, 30.0).intersect(rows);
        if chip.is_empty() {
            return;
        }
        self.scene.rounded(chip, t.overlay, 6.0);
        self.scene.outline(chip, t.accent);
        let text = fit(self.tm, &text, SIZE, (chip.w - 20.0).max(0.0)).into_owned();
        self.scene.text(Point::new(chip.center_x(), chip.center_y()), text, SIZE, t.text, Align::Center, chip);
    }

    fn palette(&mut self) {
        let (app, t, m) = (self.app, self.t, self.m);
        let Mode::Palette(p) = &app.mode else {
            return;
        };
        self.scene.rect(m.window, t.backdrop);
        self.hits.push(m.window, Hit::Backdrop);

        let w = (m.window.w - 40.0).clamp(0.0, 560.0);
        let shown = p.rows.len().min(PALETTE_ROWS);
        let list_h = if shown == 0 { 40.0 } else { shown as f32 * 30.0 + 8.0 };
        let h = 46.0 + list_h;
        let x = (m.window.w - w) * 0.5;
        let y = (m.window.h * 0.16).clamp(8.0, 96.0);
        let panel = Rect::new(x, y, w, h);
        if panel.is_empty() {
            return;
        }
        self.scene.rounded(panel, t.overlay, 8.0);
        self.scene.outline(panel, t.border);
        self.hits.push(panel, Hit::PalettePanel);

        let input = Rect::new(x + 16.0, y + 6.0, (w - 32.0).max(0.0), 34.0);
        self.field(input, &p.field, 14.0, "Type a command");
        self.scene.rect(Rect::new(x, y + 45.0, w, 1.0), t.border);

        if shown == 0 {
            self.scene.text(
                Point::new(panel.center_x(), y + 46.0 + 20.0),
                "No matching command",
                12.5,
                t.text_faint,
                Align::Center,
                panel,
            );
            return;
        }
        // Keep the highlighted row inside the ten that are shown.
        let start = (p.highlight + 1).saturating_sub(PALETTE_ROWS);
        for (k, row) in p.rows.iter().enumerate().skip(start).take(PALETTE_ROWS) {
            let r = Rect::new(x + 6.0, y + 50.0 + (k - start) as f32 * 30.0, w - 12.0, 28.0);
            if k == p.highlight {
                self.scene.rounded(r, t.selected, 5.0);
            } else if self.hover(r) {
                self.scene.rounded(r, t.hover, 5.0);
            }
            let cy = r.center_y();
            let spec = row.command.spec();
            let color = if app.can(row.command) { t.text } else { t.text_faint };
            self.scene.text(Point::new(r.x + 10.0, cy), spec.title, 13.0, color, Align::Left, r);
            let after = r.x + 10.0 + text_width(self.tm, spec.title, 13.0) + 10.0;
            self.scene.text(Point::new(after, cy), spec.category, 11.0, t.text_faint, Align::Left, r);
            self.scene.text(
                Point::new(r.right() - 10.0, cy),
                row.chord.as_str(),
                11.5,
                t.text_faint,
                Align::Right,
                r,
            );
            self.hits.push(r, Hit::PaletteItem(k));
        }
    }
}

/// `+3` for tags that did not fit. A fixed table, because this runs per row per
/// frame and must not format; past the table it says "more" rather than a number.
fn more_label(n: usize) -> Option<&'static str> {
    const LABELS: [&str; 9] = ["+1", "+2", "+3", "+4", "+5", "+6", "+7", "+8", "+9"];
    match n {
        0 => None,
        1..=9 => Some(LABELS[n - 1]),
        _ => Some("+9\u{2026}"),
    }
}
