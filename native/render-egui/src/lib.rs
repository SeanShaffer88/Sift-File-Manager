//! Sift's egui adapter.
//!
//! egui is used here as two things and nothing more: a canvas that turns shapes
//! into GPU triangles, and a source of input events. None of its widgets, layout
//! or interaction handling is involved. What is on screen, where it is, and what
//! a click on it means are all decided by `sift-core`; this crate translates.
//!
//! | Module    | Direction        | Does                                            |
//! |-----------|------------------|-------------------------------------------------|
//! | `input`   | egui → core      | events to [`InputEvent`]s                       |
//! | `measure` | core → egui      | "how wide is this character?"                   |
//! | `paint`   | core → egui      | [`Scene`](sift_core::scene::Scene) to shapes    |
//!
//! [`Frontend::frame`] strings those together into one frame. It needs an
//! `egui::Context` and nothing else — no window, no GPU — which is why it can be
//! run and measured headlessly.

#![forbid(unsafe_code)]

pub mod input;
pub mod measure;
pub mod paint;

use measure::{AdvanceCache, EguiMeasure};
use paint::Painted;
use sift_core::driver::Driver;
use sift_core::geom::Color;
use sift_core::input::InputEvent;
use sift_core::layout::Frame;
use sift_core::perf::Ring;
use sift_core::scene::Cursor;
use sift_core::theme::Theme;
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// Frame times kept for the diagnostics panel.
const PERF_WINDOW: usize = 512;
/// The summary line is rebuilt this often, not every frame: it is text for a
/// person to read, and a figure that changes sixty times a second is unreadable.
const PERF_LINE_EVERY: u64 = 30;

/// What one call to [`Frontend::frame`] did.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FrameReport {
    /// Input events delivered to the application, including the clock tick.
    pub inputs: usize,
    /// Finished work collected from the backends.
    pub events: usize,
    pub painted: Painted,
    /// Time spent in this call, in milliseconds: collecting work, handling input,
    /// laying out and emitting shapes. Tessellation and the GPU are after it.
    pub cpu_ms: f32,
    /// The application asked to close, and the window has been told.
    pub quit: bool,
}

/// The per-window state of the adapter.
#[derive(Debug)]
pub struct Frontend {
    theme: Theme,
    advances: AdvanceCache,
    times: Ring,
    perf_line: String,
    inputs: Vec<InputEvent>,
    /// Remembers what it takes to recognise a paste that was never reported.
    paste_watch: input::PasteWatch,
    /// The window size last reported to the application.
    size: Option<(f32, f32)>,
    frames: u64,
}

impl Default for Frontend {
    fn default() -> Frontend {
        Frontend::new(Theme::dark())
    }
}

impl Frontend {
    pub fn new(theme: Theme) -> Frontend {
        Frontend {
            theme,
            advances: AdvanceCache::default(),
            times: Ring::new(PERF_WINDOW),
            perf_line: String::new(),
            inputs: Vec::new(),
            paste_watch: input::PasteWatch::default(),
            size: None,
            frames: 0,
        }
    }

    /// Settings Sift wants from egui, applied once when the window is created.
    pub fn configure(ctx: &egui::Context) {
        // egui zooms on Ctrl+Plus and Ctrl+Minus by itself. Every interaction in
        // Sift goes through the command registry, so a shortcut the registry does
        // not know about is switched off rather than left as a surprise.
        ctx.options_mut(|options| options.zoom_with_keyboard = false);
    }

    /// The colour the window is cleared to before anything is drawn, as the
    /// gamma-space floats the renderer wants. Matching the list background means
    /// a resize shows that colour rather than a flash of something else.
    pub fn clear_color(&self) -> [f32; 4] {
        paint::color(self.theme.surface).to_normalized_gamma_f32()
    }

    pub fn theme(&self) -> &Theme {
        &self.theme
    }

    /// The window background as a core colour, for callers that need it early.
    pub fn background(&self) -> Color {
        self.theme.surface
    }

    /// Frame times recorded so far.
    pub fn times(&self) -> &Ring {
        &self.times
    }

    pub fn advances(&self) -> &AdvanceCache {
        &self.advances
    }

    /// Run one frame: collect finished work, deliver input, lay out, paint.
    ///
    /// `now_ms` is the wall clock in milliseconds since the Unix epoch; it is
    /// the only time the application ever sees. Call from inside an egui frame.
    pub fn frame(&mut self, ctx: &egui::Context, driver: &mut Driver, now_ms: i64) -> FrameReport {
        let started = Instant::now();

        // 1. Work that finished since the last frame.
        let pumped = driver.pump();

        // 2. Input. The clock first, so everything after it is timestamped
        //    correctly; then the size, so clicks land on the current layout.
        self.inputs.clear();
        self.inputs.push(InputEvent::Tick { now_ms });
        let screen = ctx.screen_rect().size();
        if self.size != Some((screen.x, screen.y)) {
            self.size = Some((screen.x, screen.y));
            self.inputs.push(InputEvent::Resize { w: screen.x, h: screen.y });
        }
        // Only copying inside the closure: egui holds a lock while it runs, and
        // calling back into the context from here would deadlock.
        let (buffer, watch) = (&mut self.inputs, &mut self.paste_watch);
        let (held, incoming) = (driver.app().mods(), driver.app().incoming());
        ctx.input(|state| {
            // The modifier keys, whenever they are not what the application
            // last heard. A drag is a copy or a move by what is held, and a
            // key pressed while the pointer is still is no other event.
            let now_held = input::mods(state.modifiers);
            if now_held != held {
                buffer.push(InputEvent::Mods(now_held));
            }
            input::translate(state, buffer);
            // Ctrl+V with files on the clipboard reaches here as nothing but
            // the key coming back up; see `PasteWatch`.
            if watch.observe(&state.events, state.modifiers, now_ms) {
                buffer.push(input::PasteWatch::chord());
            }
            // Files dragged from another program. The window layer says how
            // many are over the window and which were let go of there, and
            // not where: it reports no position for either.
            let over = state.raw.hovered_files.len();
            if over != incoming {
                buffer.push(InputEvent::FilesHover { count: over });
            }
            let dropped: Vec<PathBuf> = state.raw.dropped_files.iter().filter_map(|file| file.path.clone()).collect();
            if !dropped.is_empty() {
                buffer.push(InputEvent::FilesDropped { paths: dropped });
            }
        });
        for event in &self.inputs {
            driver.input(event);
        }

        // 3. Lay out and paint. The scene borrows from the application, so it
        //    is built, drawn and dropped before anything else touches the driver.
        let painted = {
            let mut measure = EguiMeasure::new(ctx, &mut self.advances);
            let frame = Frame { perf_line: &self.perf_line };
            let scene = driver.frame(&self.theme, &mut measure, &frame);
            let painter = ctx.layer_painter(egui::LayerId::background());
            paint::paint(&painter, &scene)
        };

        // 4. What the window should do next.
        ctx.set_cursor_icon(match driver.cursor() {
            Cursor::Arrow => egui::CursorIcon::Default,
            Cursor::Text => egui::CursorIcon::Text,
            Cursor::NoDrop => egui::CursorIcon::NoDrop,
        });
        let quit = driver.quit_requested();
        if quit {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        if pumped.more {
            // Work was left over: come straight back.
            ctx.request_repaint();
        } else if let Some(ms) = driver.app().next_wake_ms() {
            // Something on screen changes by itself at a known time — a caret
            // blinks, a message expires. Sleep until exactly then.
            //
            // egui wakes one predicted frame early, so that a frame is on screen
            // by the deadline. Here that would mean drawing a frame in which
            // nothing has changed yet and another straight after it, for every
            // blink. Adding the same amount back makes the one wake land on the
            // moment the picture actually changes.
            let early = ctx.input(|state| state.predicted_dt);
            let early = Duration::try_from_secs_f32(early).unwrap_or(Duration::ZERO);
            ctx.request_repaint_after(Duration::from_millis(ms.unsigned_abs()) + early);
        }
        // Otherwise: nothing. An idle window is not redrawn until there is
        // input or a worker wakes it.

        // 5. Bookkeeping.
        let cpu_ms = started.elapsed().as_secs_f32() * 1000.0;
        self.times.record(cpu_ms);
        self.frames += 1;
        if self.frames % PERF_LINE_EVERY == 1 {
            if let Some(summary) = self.times.summary() {
                self.perf_line = summary.line();
            }
        }

        FrameReport { inputs: self.inputs.len(), events: pumped.events, painted, cpu_ms, quit }
    }
}
