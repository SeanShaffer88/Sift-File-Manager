//! The frame-cost harness: what a frame costs on the CPU, with no window.
//!
//! It drives the same objects the window drives — the core's `Driver`, the egui
//! adapter's `Frontend`, a real `egui::Context` with its real fonts — over
//! listings of a thousand, ten thousand and a hundred thousand entries, and times
//! each frame. Nothing here is a model of the application; it is the application
//! with the window taken away.
//!
//! What is measured
//!
//! * **load** — scanning (from memory, so the disk is not in the figure),
//!   formatting every row once, and the first sort. One run per size.
//! * **sort**, **filter** — re-ordering the whole listing. A few runs per size.
//! * **key press** — handling one cursor key, before anything is drawn. Timed on
//!   its own, in microseconds, because it is small enough to hide inside a frame:
//!   work that visits every entry on each key press adds a tenth of a millisecond
//!   to a frame at a hundred thousand entries and is easy to miss there, but
//!   makes the key press itself a hundred times dearer, which is not.
//! * **frame** — one call to `Frontend::frame`: collecting finished work,
//!   delivering input, laying out the visible rows and emitting shapes.
//! * **tessellate** — egui turning those shapes into triangles.
//!
//! Frames are timed in three conditions:
//!
//! * *idle* — the same picture drawn again. Every piece of text is already laid
//!   out, so this is the floor.
//! * *scrolling* — one wheel notch a frame. Three new rows enter; the rest were
//!   on screen a frame ago.
//! * *paging* — Page Up or Page Down every frame. Every row on screen is new, so
//!   every piece of text is laid out from scratch. This is the ceiling, and the
//!   figure to quote: it is what dragging the scrollbar through a long folder
//!   costs.
//!
//! What is not measured: uploading to the GPU and presenting. That needs a
//! device, and there is none here.
//!
//! About the statistics: a tail percentile is reported only from at least 200
//! samples (`sift_core::perf::MIN_SAMPLES`), which is why each condition runs 400
//! frames. Figures that come from a handful of runs are printed as a range with
//! their count, never as a percentile.
//!
//! `--check` turns one property into an exit code: what a key press and a frame
//! cost must not grow with the length of the listing. It compares medians
//! measured in the same process on the same machine, so it holds on a slow runner
//! as well as a fast one, which a fixed budget in milliseconds would not.

use egui::{pos2, vec2, Event as EguiEvent, Modifiers, MouseWheelUnit, RawInput};
use sift_core::command::{Command, Motion};
use sift_core::driver::{Backend, Driver};
use sift_core::effects::perform;
use sift_core::entry::{Entry, Listing};
use sift_core::input::{InputEvent, Key, Mods};
use sift_core::meta::Metadata;
use sift_core::perf::{Ring, Summary, MIN_SAMPLES};
use sift_core::ports::{Cancel, ScanError, Scanner};
use sift_core::state::{Config, Effect, Event, Load};
use sift_core::view::SortKey;
use sift_render_egui::Frontend;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Instant;

const T0: i64 = 1_796_116_545_509;
const WINDOW: egui::Vec2 = vec2(1180.0, 720.0);
/// Frames per condition. Twice the minimum for a tail figure.
const DEFAULT_FRAMES: usize = 400;
const SIZES: [usize; 3] = [1_000, 10_000, 100_000];

/// Wheel notches in one direction before the scrolling run turns round.
const SCROLL_SPAN: usize = 100;
/// Pages in one direction before the paging run turns round.
const PAGE_SPAN: usize = 10;

/// Key presses timed per listing.
const KEY_PRESSES: usize = 2_000;

/// `--check`: a median over the largest listing may be at most this many times
/// the median over the smallest, plus an allowance.
const MAX_GROWTH: f32 = 3.0;
/// The allowance for a frame, in milliseconds. A median of a few hundredths of
/// a millisecond is at the mercy of the scheduler; without this, a wobble of
/// that size on a busy runner would read as a regression.
const FRAME_SLACK_MS: f32 = 0.05;
/// The allowance for a key press, in milliseconds (so: twenty microseconds).
const KEY_SLACK_MS: f32 = 0.02;

// ---- a directory that exists only in memory -------------------------------------

struct Synthetic {
    dir: PathBuf,
    entries: Vec<Entry>,
}

/// `n` entries with the variety a real folder has: folders among the files,
/// several kinds, names of very different lengths, sizes across nine orders of
/// magnitude. Generated arithmetically, so every run sees the same listing.
///
/// Names begin with their number. That is what makes listings of different
/// lengths comparable: sorted by name, neighbours cycle through every stem and
/// every kind, so any screenful — at any size, anywhere in the list — holds the
/// same mix of short and long names. With the stem first, the list would end in
/// a long run of the longest name, and only a large listing has enough of those
/// to fill every page: the large listing would look slower for a reason that is
/// about the test data rather than about length.
fn synthetic(n: usize) -> Synthetic {
    const STEMS: [&str; 8] = [
        "report",
        "IMG",
        "notes from the quarterly planning meeting",
        "main",
        "backup",
        "invoice",
        "a",
        "Screenshot 2026-11-30 at 14.02.11 (edited) (final) (2)",
    ];
    const EXTENSIONS: [&str; 10] = ["md", "rs", "png", "zip", "pdf", "txt", "json", "docx", "jpg", "log"];
    let mut entries = Vec::with_capacity(n);
    for i in 0..n {
        let stem = STEMS[i % STEMS.len()];
        // A cheap scramble so neighbouring entries differ in size and age.
        let scrambled = (i as u64).wrapping_mul(2_654_435_761) % 1_000_003;
        let modified = T0 - (scrambled as i64) * 61_000;
        if i % 11 == 0 {
            entries.push(Entry::dir(&format!("{i:06} {stem}"), Some(modified)));
        } else {
            let ext = EXTENSIONS[i % EXTENSIONS.len()];
            let size = scrambled.wrapping_mul(scrambled) % 4_000_000_000;
            entries.push(Entry::file(&format!("{i:06} {stem}.{ext}"), Some(size), Some(modified)));
        }
    }
    Synthetic { dir: PathBuf::from("/bench"), entries }
}

impl Scanner for Synthetic {
    fn scan(&self, dir: &Path, _cancel: &Cancel) -> Result<Listing, ScanError> {
        if dir == self.dir {
            Ok(Listing { dir: dir.to_path_buf(), entries: self.entries.clone(), unreadable: 0 })
        } else {
            Err(ScanError::NotFound { path: dir.to_path_buf() })
        }
    }
}

/// Performs listing and sorting on the calling thread, inside `submit`. The
/// window uses worker threads for this; here the point is to time the work
/// itself, without a scheduler in the figure.
struct Inline {
    scanner: Synthetic,
    done: VecDeque<Event>,
}

impl Backend for Inline {
    fn name(&self) -> &'static str {
        "inline"
    }

    fn submit(&mut self, effect: Effect) -> Option<Effect> {
        match perform(effect, &self.scanner, &Cancel::new()) {
            Ok(event) => {
                self.done.push_back(event);
                None
            }
            Err(other) => Some(other),
        }
    }

    fn poll(&mut self) -> Option<Event> {
        self.done.pop_front()
    }
}

// ---- measuring ---------------------------------------------------------------------

fn ms_since(start: Instant) -> f32 {
    start.elapsed().as_secs_f32() * 1000.0
}

/// A few timings that are too few to summarise as anything but a range.
struct Few(Vec<f32>);

impl Few {
    fn text(&self) -> String {
        let lo = self.0.iter().copied().fold(f32::INFINITY, f32::min);
        let hi = self.0.iter().copied().fold(0.0f32, f32::max);
        format!("{lo:.2} to {hi:.2} ms over {} runs", self.0.len())
    }
}

struct Condition {
    frame: Summary,
    tessellate: Summary,
    /// Frame and tessellation added per frame, then summarised: the CPU time a
    /// frame takes before the GPU is involved. Not the sum of the two rows
    /// above — a tail percentile of a sum is not the sum of tail percentiles.
    both: Summary,
    shapes: usize,
}

struct Report {
    entries: usize,
    load_ms: f32,
    sort: Few,
    filter: Few,
    /// Handling one cursor key, with nothing drawn.
    key_press: Summary,
    idle: Condition,
    scrolling: Condition,
    paging: Condition,
    /// Whole rows that fit in the list at this window size.
    rows_shown: usize,
}

struct Rig {
    ctx: egui::Context,
    front: Frontend,
    driver: Driver,
    now: i64,
    time: f64,
}

impl Rig {
    /// One frame through egui, exactly as the window runs it. Returns the time
    /// in `Frontend::frame`, the time to tessellate, and the number of shapes.
    fn frame(&mut self, events: Vec<EguiEvent>) -> (f32, f32, usize) {
        self.now += 16;
        self.time += 0.016;
        let raw = RawInput {
            screen_rect: Some(egui::Rect::from_min_size(pos2(0.0, 0.0), WINDOW)),
            time: Some(self.time),
            events,
            focused: true,
            ..Default::default()
        };
        let (front, driver, now) = (&mut self.front, &mut self.driver, self.now);
        let mut frame_ms = 0.0;
        let out = self.ctx.run(raw, |ctx| frame_ms = front.frame(ctx, driver, now).cpu_ms);
        let shapes = out.shapes.len();
        let started = Instant::now();
        let triangles = self.ctx.tessellate(out.shapes, out.pixels_per_point);
        let tessellate_ms = ms_since(started);
        // Keep the result alive until after the clock is read, so that freeing
        // it is not attributed to the next frame's layout.
        drop(triangles);
        (frame_ms, tessellate_ms, shapes)
    }

    fn condition(&mut self, frames: usize, mut events: impl FnMut(usize) -> Vec<EguiEvent>) -> Condition {
        let mut frame = Ring::new(frames);
        let mut tessellate = Ring::new(frames);
        let mut both = Ring::new(frames);
        let mut shapes = 0;
        for i in 0..frames {
            let (f, t, s) = self.frame(events(i));
            frame.record(f);
            tessellate.record(t);
            both.record(f + t);
            shapes = shapes.max(s);
        }
        Condition {
            frame: frame.summary().expect("at least one frame was run"),
            tessellate: tessellate.summary().expect("at least one frame was run"),
            both: both.summary().expect("at least one frame was run"),
            shapes,
        }
    }
}

fn measure(entries: usize, frames: usize) -> Report {
    let ctx = egui::Context::default();
    Frontend::configure(&ctx);

    // Load: from the request to the listing being installed.
    let started = Instant::now();
    let driver = Driver::new(
        Config {
            start: PathBuf::from("/bench"),
            places: Vec::new(),
            meta: Metadata::default(),
            now_ms: T0,
            size: (WINDOW.x, WINDOW.y),
        },
        vec![Box::new(Inline { scanner: synthetic(entries), done: VecDeque::new() })],
    );
    let mut rig = Rig { ctx, front: Frontend::default(), driver, now: T0, time: 0.0 };
    rig.driver.pump();
    let load_ms = ms_since(started);
    assert!(matches!(rig.driver.app().load(), Load::Idle), "the synthetic listing failed to load");
    assert_eq!(rig.driver.app().model().len(), entries, "every entry is listed");

    // Go to the end of the list. Folders sort first, and a long listing has
    // thousands of them: measured from the top, a hundred thousand entries would
    // be four hundred frames of nothing but folder rows, which are cheaper to
    // draw and repeat the same text — the large listing would look *better* than
    // the small one for a reason that has nothing to do with its length. At the
    // end, every size is showing files.
    rig.driver.run(Command::Move(Motion::End));

    // Warm up: the first frames build the font atlas and fill the width cache,
    // which happens once in the life of a window and is not a frame cost.
    for _ in 0..20 {
        rig.frame(Vec::new());
    }

    let idle = rig.condition(frames, |_| Vec::new());

    // Scrolling: one wheel notch (three rows) every frame — a hundred notches
    // up, a hundred back down, and again. Each frame lays out rows the previous
    // one did not show, and by the time a row comes round again egui has dropped
    // its cached layout, so no frame gets its text for free. Every size covers
    // the same three hundred rows' worth of distance, all of them files.
    assert!(entries >= 400, "the scrolling run needs room: {entries} entries is too few");
    let scrolling = rig.condition(frames, |i| {
        let up = (i / SCROLL_SPAN) % 2 == 0;
        vec![EguiEvent::MouseWheel {
            unit: MouseWheelUnit::Line,
            delta: vec2(0.0, if up { 1.0 } else { -1.0 }),
            modifiers: Modifiers::NONE,
        }]
    });

    // Paging: a full page every frame — ten pages up, ten back down, and again.
    // No row survives from one frame to the next.
    let top_before = rig.driver.app().scroll();
    let paging = rig.condition(frames, |i| {
        let key = if (i / PAGE_SPAN) % 2 == 0 { egui::Key::PageUp } else { egui::Key::PageDown };
        vec![EguiEvent::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }]
    });
    let rows_shown = rig.driver.app().metrics().page_rows();
    assert!(
        frames < PAGE_SPAN || rig.driver.app().selection().lead().is_some(),
        "paging moves the focus, so there is one"
    );
    // A run that ends mid-span has moved; one that ends on a whole number of
    // round trips is back where it began. Either way the keys reached the list.
    let moved = (rig.driver.app().scroll() - top_before).abs() > 1.0 || frames % (2 * PAGE_SPAN) == 0;
    assert!(moved, "the paging keys did not scroll the list");

    // Key presses, with no frame in between: Page Up and Page Down in the same
    // pattern as above, timing only what the application does with the key.
    let mut presses = Ring::new(KEY_PRESSES);
    for i in 0..KEY_PRESSES {
        let key = if (i / PAGE_SPAN) % 2 == 0 { Key::PageUp } else { Key::PageDown };
        let event = InputEvent::Key { key, mods: Mods::NONE, repeat: false };
        let started = Instant::now();
        rig.driver.input(&event);
        presses.record(ms_since(started));
    }
    let key_press = presses.summary().expect("key presses were timed");

    // Sorting: by each column in turn. The time is from the command to the new
    // order being installed.
    let mut sort = Vec::new();
    for key in [SortKey::Size, SortKey::Modified, SortKey::Kind, SortKey::Name, SortKey::Name] {
        let started = Instant::now();
        rig.driver.run(Command::Sort(key));
        rig.driver.pump();
        sort.push(ms_since(started));
    }

    // Filtering: typing "0042" one character at a time; every keystroke filters
    // the whole listing again.
    let mut filter = Vec::new();
    rig.driver.run(Command::Filter);
    for ch in ["0", "0", "4", "2"] {
        let started = Instant::now();
        rig.driver.input(&InputEvent::Text(ch.to_string()));
        rig.driver.pump();
        filter.push(ms_since(started));
    }
    let matching = rig.driver.app().model().len();
    assert!(matching > 0 && matching < entries, "the filter narrowed {entries} entries to {matching}");

    Report {
        entries,
        load_ms,
        sort: Few(sort),
        filter: Few(filter),
        key_press,
        idle,
        scrolling,
        paging,
        rows_shown,
    }
}

// ---- reporting -----------------------------------------------------------------------

/// Median, p99 and maximum as three fixed-width columns.
fn columns(s: &Summary) -> String {
    let p99 = match s.p99_ms {
        Some(p99) => format!("{p99:>7.3}"),
        // Too few samples for a tail figure: leave the column empty instead
        // of printing the maximum under a grander name.
        None => format!("{:>7}", "-"),
    };
    format!("{:>7.3} {p99} {:>7.3}", s.median_ms, s.max_ms)
}

fn print_report(r: &Report) {
    println!("{} entries ({} rows on screen)", r.entries, r.rows_shown);
    println!("    load    {:.2} ms (one run: scan from memory, format every row, first sort)", r.load_ms);
    println!("    sort    {}", r.sort.text());
    println!("    filter  {}", r.filter.text());
    let k = &r.key_press;
    let p99 = k.p99_ms.map_or_else(|| "-".to_string(), |v| format!("{:.2}", v * 1000.0));
    println!(
        "    key     median {:.2} µs, p99 {p99} µs, max {:.2} µs over {} presses (one cursor key, nothing drawn)",
        k.median_ms * 1000.0,
        k.max_ms * 1000.0,
        k.n
    );
    println!("    {:<10} {:^23}   {:^23}   {:^23}", "", "frame (ms)", "tessellate (ms)", "both (ms)");
    let heads = format!("{:>7} {:>7} {:>7}", "median", "p99", "max");
    println!("    {:<10} {heads}   {heads}   {heads}   shapes", "");
    for (name, c) in [("idle", &r.idle), ("scrolling", &r.scrolling), ("paging", &r.paging)] {
        println!(
            "    {name:<10} {}   {}   {}   {:>6}",
            columns(&c.frame),
            columns(&c.tessellate),
            columns(&c.both),
            c.shapes
        );
    }
}

struct Args {
    frames: usize,
    check: bool,
}

fn parse_args() -> Result<Args, String> {
    let mut args = Args { frames: DEFAULT_FRAMES, check: false };
    let mut it = std::env::args().skip(1);
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--check" => args.check = true,
            "--frames" => {
                let value = it.next().ok_or("--frames needs a number")?;
                args.frames = value.parse().map_err(|_| format!("--frames: {value:?} is not a number"))?;
                if args.frames == 0 {
                    return Err("--frames must be at least 1".to_string());
                }
            }
            "-h" | "--help" => {
                return Err("usage: sift-bench [--frames N] [--check]".to_string());
            }
            other => return Err(format!("unknown argument {other:?}; try --help")),
        }
    }
    Ok(args)
}

fn main() -> ExitCode {
    let args = match parse_args() {
        Ok(args) => args,
        Err(message) => {
            eprintln!("{message}");
            return ExitCode::from(2);
        }
    };

    println!("sift-bench: CPU cost of a frame, no window, no GPU");
    println!(
        "window {}x{} logical px; {} frames per condition; build: {}",
        WINDOW.x,
        WINDOW.y,
        args.frames,
        if cfg!(debug_assertions) { "debug (unoptimised: use --release for figures worth quoting)" } else { "release" }
    );
    if args.frames < MIN_SAMPLES {
        println!("note: fewer than {MIN_SAMPLES} frames, so no tail percentile will be reported");
    }
    println!();

    let reports: Vec<Report> = SIZES.iter().map(|&n| measure(n, args.frames)).collect();
    for report in &reports {
        print_report(report);
        println!();
    }
    println!("not measured: GPU upload and present. That needs a device.");

    let (small, large) = (&reports[0], &reports[reports.len() - 1]);
    println!();
    println!(
        "does it cost more when the listing is longer? (medians, {} against {} entries)",
        small.entries, large.entries
    );
    let mut failed = false;
    let comparisons = [
        ("key press", &small.key_press, &large.key_press, KEY_SLACK_MS),
        ("idle frame", &small.idle.frame, &large.idle.frame, FRAME_SLACK_MS),
        ("scrolling frame", &small.scrolling.frame, &large.scrolling.frame, FRAME_SLACK_MS),
        ("paging frame", &small.paging.frame, &large.paging.frame, FRAME_SLACK_MS),
    ];
    for (name, a, b, slack) in comparisons {
        let limit = a.median_ms * MAX_GROWTH + slack;
        let ok = b.median_ms <= limit;
        println!(
            "    {name:<16} {:>8.4} ms against {:>8.4} ms, limit {:>7.4} ms: {}",
            a.median_ms,
            b.median_ms,
            limit,
            if ok { "no" } else { "YES — it grows with the listing" }
        );
        failed |= !ok;
    }

    // The target the project set itself is 8 ms at the 99th percentile for a
    // whole frame. This harness sees only the CPU part of one, so it can show
    // how much of the budget that part uses, and cannot show the target is met.
    let worst = reports
        .iter()
        .flat_map(|r| [&r.idle.both, &r.scrolling.both, &r.paging.both])
        .filter_map(|s| s.p99_ms)
        .reduce(f32::max);
    println!();
    match worst {
        Some(p99) => println!(
            "worst p99 of frame + tessellate across every size and condition: {p99:.3} ms, {:.1} % of an 8 ms frame.\nThe rest of that budget is the GPU's, and this harness does not measure it.",
            p99 / 8.0 * 100.0
        ),
        None => println!("no p99 is reported: fewer than {MIN_SAMPLES} frames per condition were run."),
    }

    if args.check && failed {
        eprintln!("--check: a cost that should be constant grows with the length of the listing");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}
