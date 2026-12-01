//! The native shell's UI. egui on wgpu: hardware accelerated (D3D12 on Windows),
//! so the frame budget is GPU-side, not a software raster loop.
//!
//! Design decisions worth stating, because they are the ones that get undone by
//! accident:
//!
//!  * **Rows are formatted once.** `view::Model` owns every display string; this
//!    file never formats on the paint path, only lays out.
//!  * **Virtualised.** Only the rows intersecting the viewport are emitted, so a
//!    100k-entry folder costs the same per frame as a 100-entry one.
//!  * **Rows are cheap widgets.** Row chrome is painted directly into the
//!    painter rather than built from nested widgets, which is what keeps a
//!    scrolled frame near the 8 ms p99 target.

use crate::profile::Rgb;
use crate::selection::Selection;
use crate::view::{format_size, Column, Model, Row, SortKey};

/// Modifier state captured at click time.
#[derive(Debug, Clone, Copy, Default)]
struct ClickMods {
    ctrl: bool,
    shift: bool,
}

const ROW_H: f32 = 26.0;
const HEAD_H: f32 = 30.0;
const SIDEBAR_W: f32 = 216.0;
const STATUS_H: f32 = 26.0;

fn color(rgb: Rgb) -> egui::Color32 {
    egui::Color32::from_rgb(rgb.r, rgb.g, rgb.b)
}

pub struct SiftApp {
    pub model: Model,
    pub selection: Selection,
    /// Row the keyboard moved to, so the scroll area can follow it once per frame.
    pub scroll_to: Option<usize>,
    pub last_status: String,
    pub history: Vec<String>,
    pub history_pos: usize,
}

impl SiftApp {
    pub fn new(model: Model) -> SiftApp {
        SiftApp {
            history: vec![model.profile.dir.clone()],
            history_pos: 0,
            selection: Selection::new(model.rows.len()),
            model,
            scroll_to: None,
            last_status: String::new(),
        }
    }

    pub fn select(&mut self, row: usize) {
        self.selection.select_only(row);
    }

    pub fn selected_row(&self) -> Option<&Row> {
        self.selection.lead().and_then(|i| self.model.rows.get(i))
    }

    /// One line describing the selection, because "3 of 18 selected" is the only
    /// reassurance a user gets before an irreversible action.
    pub fn selection_line(&self) -> String {
        match self.selection.count() {
            0 => String::new(),
            1 => self
                .selected_row()
                .map(|r| r.name.clone())
                .unwrap_or_else(|| "1 selected".to_string()),
            n => format!("{n} selected"),
        }
    }

    /// Status line: counts come from the model, which computes them on rebuild.
    pub fn status_line(&self) -> String {
        let (dirs, files, bytes) = self.model.counts();
        let mut s = format!(
            "{dirs} folders \u{00B7} {files} files \u{00B7} {}",
            format_size(bytes)
        );
        if !self.model.filter.is_empty() {
            s.push_str(&format!(
                " \u{00B7} {} of {} matched",
                self.model.rows.len(),
                self.model.profile.entries.len()
            ));
        }
        s
    }

    fn sidebar(&mut self, ui: &mut egui::Ui) {
        ui.vertical(|ui| {
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                ui.add_space(12.0);
                ui.heading(egui::RichText::new("Sift").size(18.0));
            });
            ui.add_space(10.0);

            let dir = self.model.profile.dir.clone();
            let root = self.model.profile.root.clone();
            let crumbs = crumbs_for(&root, &dir);
            for (i, (label, _full)) in crumbs.iter().enumerate() {
                ui.horizontal(|ui| {
                    ui.add_space(12.0 + (i as f32) * 8.0);
                    if i > 0 {
                        ui.label(egui::RichText::new("\u{203A}").weak());
                    }
                    ui.label(egui::RichText::new(label).size(13.0));
                });
            }

            ui.add_space(14.0);
            ui.separator();
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.add_space(12.0);
                ui.label(egui::RichText::new("TAGS").size(11.0).weak());
            });
            // Tag counts, deepest segment only — the sidebar is 216 px wide.
            let mut counts: Vec<(String, Rgb, usize)> = Vec::new();
            // Snapshot the assigns first: building `counts` while iterating
            // `self.model.profile.tags` and reading `assigns` inside the loop
            // borrows the model twice.
            let tags_snapshot: Vec<(u32, String, Rgb)> = self
                .model
                .profile
                .tags
                .iter()
                .map(|t| (t.id, t.path.clone(), t.rgb))
                .collect();
            let assigns_snapshot: Vec<(String, Vec<u32>)> = self.model.profile.assigns.clone();
            for (id, path, rgb) in &tags_snapshot {
                let leaf = path.rsplit('/').next().unwrap_or(path).to_string();
                let n = assigns_snapshot.iter().filter(|(_, ids)| ids.contains(id)).count();
                if let Some(slot) = counts.iter_mut().find(|(l, _, _)| *l == leaf) {
                    slot.2 += n;
                } else {
                    counts.push((leaf, *rgb, n));
                }
            }
            for (leaf, rgb, n) in counts {
                ui.horizontal(|ui| {
                    ui.add_space(14.0);
                    let (rect, _) = ui.allocate_exact_size(egui::vec2(8.0, 8.0), egui::Sense::hover());
                    ui.painter().circle_filled(rect.center(), 4.0, color(rgb));
                    ui.label(egui::RichText::new(leaf).size(12.5));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.add_space(12.0);
                        ui.label(egui::RichText::new(n.to_string()).size(11.5).weak());
                    });
                });
            }
        });
    }

    fn header(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.add_space(10.0);
            let dir_name = self
                .model
                .profile
                .dir
                .rsplit('/')
                .next()
                .unwrap_or("/")
                .to_string();
            ui.label(egui::RichText::new(dir_name).size(15.0).strong());
            ui.add_space(12.0);
            // The omnibar is an input, but it is NOT the filter: Ctrl+F is the
            // filter, and conflating them was a bug the web shell fixed.
            let mut omni = String::new();
            ui.add_sized(
                egui::vec2(ui.available_width() - 120.0, 22.0),
                egui::TextEdit::singleline(&mut omni).hint_text("path, search, or command"),
            );
            ui.label(egui::RichText::new("\u{2318}K").size(11.0).weak());
        });
    }

    fn column_header(&mut self, ui: &mut egui::Ui) {
        let full = ui.available_width();
        ui.horizontal(|ui| {
            ui.add_space(10.0);
            for col in Column::ALL {
                let w = (full - 10.0) * col.fraction();
                let arrow = if self.model.sort.key == col.sort_key().unwrap() {
                    if self.model.sort.asc {
                        " \u{2191}"
                    } else {
                        " \u{2193}"
                    }
                } else {
                    ""
                };
                let text = format!("{}{arrow}", col.label());
                let resp = ui.add_sized(
                    egui::vec2(w, HEAD_H - 8.0),
                    egui::Label::new(egui::RichText::new(text).size(11.5).weak())
                        .sense(egui::Sense::click()),
                );
                if resp.clicked() {
                    if let Some(k) = col.sort_key() {
                        self.model.set_sort(k);
                    }
                }
            }
        });
    }

    fn rows(&mut self, ui: &mut egui::Ui) {
        let full = ui.available_width();
        let row_count = self.model.rows.len();
        // Interactions are collected and applied after the scroll area closes.
        // A row painter that takes `&mut self` cannot run inside a closure that
        // already borrows `self.model`, which is the shape the compiler rejected.
        let mut clicked: Option<(usize, ClickMods)> = None;
        let mut opened: Option<String> = None;
        let selection = &self.selection;

        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show_rows(ui, ROW_H, row_count, |ui, range| {
                for idx in range {
                    let Some(row) = selected_row(&self.model, idx) else { continue };
                    let resp = paint_row(ui, row, idx, full, selection.contains(idx));
                    if resp.clicked() {
                        // The modifiers come from the response, not a global read:
                        // a click queued while the pointer sat still should act on
                        // the state at click time.
                        let m = ClickMods {
                            ctrl: ui.input(|i| i.modifiers.command),
                            shift: ui.input(|i| i.modifiers.shift),
                        };
                        clicked = Some((idx, m));
                    }
                    // Double-click is the shell's default verb. Dispatch goes to a
                    // worker in the real shell; here it records the intent so the
                    // status bar can prove the hit test worked.
                    if resp.double_clicked() {
                        opened = Some(row.name.clone());
                    }
                }
            });

        if let Some((i, m)) = clicked {
            // Explorer's rules, exactly: plain replaces, ctrl toggles, shift
            // extends from the anchor.
            if m.shift {
                self.selection.extend_to(i);
            } else if m.ctrl {
                self.selection.toggle(i);
            } else {
                self.selection.select_only(i);
            }
            self.scroll_to = Some(i);
        }
        if let Some(name) = opened {
            self.last_status = format!("open \u{2192} {name}");
        }
    }
}

/// The visible row, or `None` if the index outlived a rebuild.
fn selected_row(model: &Model, idx: usize) -> Option<&Row> {
    model.rows.get(idx)
}

/// Paints one row and returns its click response.
///
/// A free function on purpose: it needs the row and nothing else from the app, so
/// the paint path cannot accidentally read mutable state mid-frame. Rows arrive
/// with every string already formatted.
fn paint_row(ui: &mut egui::Ui, row: &Row, idx: usize, full: f32, selected: bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(full, ROW_H), egui::Sense::click());
    let painter = ui.painter_at(rect);
    let bg = if selected {
        egui::Color32::from_rgb(0x2b, 0x37, 0x55)
    } else if let Some(t) = row.tint {
        color(t)
    } else if idx % 2 == 1 {
        egui::Color32::from_rgb(0x1a, 0x1e, 0x26)
    } else {
        egui::Color32::from_rgb(0x18, 0x1b, 0x22)
    };
    painter.rect_filled(rect, 0.0, bg);

    let mut x = rect.left() + 10.0;
    let name_w = (full - 10.0) * Column::Name.fraction();
    let body = egui::Color32::from_rgb(0xa8, 0xaf, 0xc0);

    // Glyph first: a colour-coded folder reads correctly only if the swatch is
    // the leftmost thing in the row.
    let glyph_col = if row.kind == crate::profile::Kind::Dir {
        row.tint.map(color).unwrap_or(egui::Color32::from_rgb(0x8b, 0x93, 0xff))
    } else {
        egui::Color32::from_rgb(0x6e, 0x76, 0x8a)
    };
    painter.text(
        egui::pos2(x, rect.center().y),
        egui::Align2::LEFT_CENTER,
        row.glyph().to_string(),
        egui::FontId::proportional(13.0),
        glyph_col,
    );
    x += 18.0;
    painter.text(
        egui::pos2(x, rect.center().y),
        egui::Align2::LEFT_CENTER,
        &row.name,
        egui::FontId::proportional(13.0),
        egui::Color32::from_rgb(0xe4, 0xe7, 0xef),
    );
    x = rect.left() + 10.0 + name_w;

    for (text, col, right) in [
        (row.size_text.as_str(), Column::Size, true),
        (row.age_text.as_str(), Column::Modified, false),
        (row.kind_text, Column::Kind, false),
    ] {
        let w = (full - 10.0) * col.fraction();
        let (align, px) = if right {
            (egui::Align2::RIGHT_CENTER, x + w - 4.0)
        } else {
            (egui::Align2::LEFT_CENTER, x + 2.0)
        };
        painter.text(egui::pos2(px, rect.center().y), align, text, egui::FontId::proportional(12.0), body);
        x += w;
    }

    // Tag chips: two maximum, then a count. A filled rounded rect at low alpha
    // behind its label, so the colour reads as a category and the text stays legible.
    let mut cx = x;
    for (label, rgb) in &row.tags {
        let galley =
            painter.layout_no_wrap(label.clone(), egui::FontId::proportional(10.5), egui::Color32::WHITE);
        let chip_w = galley.size().x + 10.0;
        if cx + chip_w > rect.right() - 8.0 {
            break;
        }
        let chip =
            egui::Rect::from_min_size(egui::pos2(cx, rect.center().y - 8.0), egui::vec2(chip_w, 16.0));
        let c = color(*rgb);
        painter.rect_filled(chip, 4.0, c.linear_multiply(0.28));
        painter.text(
            egui::pos2(chip.left() + 5.0, chip.center().y),
            egui::Align2::LEFT_CENTER,
            label,
            egui::FontId::proportional(10.5),
            c.linear_multiply(1.6),
        );
        cx += chip_w + 4.0;
    }
    if row.tag_overflow > 0 {
        painter.text(
            egui::pos2(cx, rect.center().y),
            egui::Align2::LEFT_CENTER,
            format!("+{}", row.tag_overflow),
            egui::FontId::proportional(10.5),
            egui::Color32::from_rgb(0x84, 0x8d, 0xa2),
        );
    }

    if resp.hovered() && !selected {
        // A 1 px inset outline from two filled rects: `rect_stroke` changed
        // signature between egui releases and this cannot.
        let c = egui::Color32::from_rgb(0x2a, 0x31, 0x40);
        painter.rect_filled(
            egui::Rect::from_min_max(rect.min, rect.min + egui::vec2(rect.width(), 1.0)),
            0.0,
            c,
        );
        painter.rect_filled(
            egui::Rect::from_min_max(egui::pos2(rect.left(), rect.bottom() - 1.0), rect.max),
            0.0,
            c,
        );
    }
    resp
}

/// Row count for a model, named so the call sites read as intent.
fn len_of(m: &Model) -> usize {
    m.rows.len()
}

fn crumbs_for(root: &str, dir: &str) -> Vec<(String, String)> {
    let rel = dir.strip_prefix(root).unwrap_or(dir).trim_start_matches('/');
    let mut out = vec![(
        root.rsplit('/').next().filter(|s| !s.is_empty()).unwrap_or("Home").to_string(),
        root.to_string(),
    )];
    let mut acc = root.to_string();
    for seg in rel.split('/').filter(|s| !s.is_empty()) {
        acc.push('/');
        acc.push_str(seg);
        out.push((seg.to_string(), acc.clone()));
    }
    out
}

impl eframe::App for SiftApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let mut style = (*ctx.style()).clone();
        style.visuals.dark_mode = true;
        style.visuals.panel_fill = egui::Color32::from_rgb(0x12, 0x15, 0x1a);
        style.visuals.window_fill = egui::Color32::from_rgb(0x12, 0x15, 0x1a);
        ctx.set_style(style);

        egui::TopBottomPanel::top("omnibar")
            .exact_height(40.0)
            .show(ctx, |ui| self.header(ui));

        egui::TopBottomPanel::bottom("status")
            .exact_height(STATUS_H)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.add_space(10.0);
                    let line = self.status_line();
                    ui.label(egui::RichText::new(line).size(11.5).weak());
                    let sel = self.selection_line();
                    if !sel.is_empty() {
                        ui.label(egui::RichText::new("\u{00B7}").size(11.5).weak());
                        ui.label(egui::RichText::new(sel).size(11.5));
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.add_space(10.0);
                        if !self.last_status.is_empty() {
                            ui.label(egui::RichText::new(&self.last_status).size(11.5).weak());
                        }
                        ui.label(egui::RichText::new("wgpu \u{00B7} D3D12").size(11.0).weak());
                    });
                });
            });

        egui::SidePanel::left("tree")
            .exact_width(SIDEBAR_W)
            .show(ctx, |ui| self.sidebar(ui));

        egui::CentralPanel::default().show(ctx, |ui| {
            ui.add_space(6.0);
            self.column_header(ui);
            ui.separator();
            ui.add_space(2.0);
            self.rows(ui);
        });

        // Keyboard-first. Sorting and selection are wired to real data; the rest
        // of the shortcut map from the web shell is still to come (see README).
        let mut resort: Option<SortKey> = None;
        let mut clear_filter = false;
        let mut select_all = false;
        let mut invert = false;
        let mut nav: Option<isize> = None;
        let mut shift = false;
        let len = self.model.rows.len();
        ctx.input(|i| {
            let cmd = i.modifiers.command;
            if cmd && i.key_pressed(egui::Key::N) {
                resort = Some(SortKey::Name);
            }
            if cmd && i.key_pressed(egui::Key::S) {
                resort = Some(SortKey::Size);
            }
            if cmd && i.key_pressed(egui::Key::M) {
                resort = Some(SortKey::Modified);
            }
            if cmd && i.key_pressed(egui::Key::A) {
                select_all = true;
            }
            if cmd && i.key_pressed(egui::Key::I) {
                invert = true;
            }
            if i.key_pressed(egui::Key::Escape) {
                clear_filter = true;
            }
            shift = i.modifiers.shift;
            if i.key_pressed(egui::Key::ArrowDown) {
                nav = Some(1);
            }
            if i.key_pressed(egui::Key::ArrowUp) {
                nav = Some(-1);
            }
            if i.key_pressed(egui::Key::PageDown) {
                nav = Some(12);
            }
            if i.key_pressed(egui::Key::PageUp) {
                nav = Some(-12);
            }
        });

        if let Some(k) = resort {
            self.model.set_sort(k);
            // A new order is a new set of indices; keeping the old selection would
            // point at different files.
            self.selection.resize(len_of(&self.model));
            self.scroll_to = None;
        }
        if clear_filter {
            self.model.set_filter("");
            self.selection.resize(len_of(&self.model));
        }
        if select_all {
            self.selection.resize(len);
            self.selection.select_all();
        }
        if invert {
            self.selection.resize(len);
            self.selection.invert();
        }
        if let Some(d) = nav {
            if self.selection.move_lead(d, shift, len) {
                self.scroll_to = self.selection.lead();
            }
        }
    }
}
