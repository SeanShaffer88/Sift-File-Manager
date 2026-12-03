//! A harness that drives the whole application with no window and no disk.
//!
//! `FakeFs` is an in-memory `Scanner`; `Harness` owns an `App`, performs its
//! effects against the fake, and lays out frames so tests can click on what a
//! user would see rather than on coordinates they made up.

#![allow(dead_code)]

use sift_core::command::Command;
use sift_core::effects::perform;
use sift_core::entry::{Entry, Listing};
use sift_core::geom::Point;
use sift_core::input::{InputEvent, Key, Mods, PointerButton};
use sift_core::layout::{build, Frame};
use sift_core::meta::Metadata;
use sift_core::ports::{Cancel, ScanError, Scanner};
use sift_core::scene::{DrawCmd, FixedMeasure, Hit, HitMap};
use sift_core::state::{App, Config, Effect, Event, Place};
use sift_core::theme::Theme;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

pub const T0: i64 = 1_796_116_545_509;

#[derive(Default)]
pub struct FakeFs {
    dirs: Mutex<HashMap<PathBuf, Result<Vec<Entry>, ScanError>>>,
    pub scans: AtomicUsize,
}

impl FakeFs {
    pub fn dir(&self, path: &str, entries: Vec<Entry>) {
        self.dirs.lock().expect("fake fs lock").insert(PathBuf::from(path), Ok(entries));
    }

    pub fn broken(&self, path: &str, error: ScanError) {
        self.dirs.lock().expect("fake fs lock").insert(PathBuf::from(path), Err(error));
    }

    pub fn scan_count(&self) -> usize {
        self.scans.load(Ordering::SeqCst)
    }
}

impl Scanner for FakeFs {
    fn scan(&self, dir: &Path, cancel: &Cancel) -> Result<Listing, ScanError> {
        self.scans.fetch_add(1, Ordering::SeqCst);
        if cancel.is_cancelled() {
            return Err(ScanError::Cancelled);
        }
        match self.dirs.lock().expect("fake fs lock").get(dir) {
            Some(Ok(entries)) => {
                Ok(Listing { dir: dir.to_path_buf(), entries: entries.clone(), unreadable: 0 })
            }
            Some(Err(e)) => Err(e.clone()),
            None => Err(ScanError::NotFound { path: dir.to_path_buf() }),
        }
    }
}

/// A small tree most tests share:
///
/// ```text
/// /w            Docs/  src/  .git/  b.txt  a10.rs  a2.rs  notes.md
/// /w/Docs       guide.md  spec.pdf
/// /w/src        main.rs
/// /w/Docs/empty (nothing)
/// ```
pub fn sample_fs() -> FakeFs {
    let fs = FakeFs::default();
    fs.dir(
        "/w",
        vec![
            Entry::file("b.txt", Some(300), Some(T0 - 5_000)),
            Entry::dir("src", Some(T0 - 90_000)),
            Entry::file("a10.rs", Some(20), Some(T0 - 1_000)),
            Entry::dir("Docs", Some(T0 - 9_000_000)),
            Entry::file("a2.rs", Some(4096), None),
            Entry::dir(".git", None),
            Entry::file("notes.md", Some(2048), Some(T0 - 86_400_000)),
        ],
    );
    fs.dir(
        "/w/Docs",
        vec![
            Entry::file("guide.md", Some(10), Some(T0)),
            Entry::file("spec.pdf", Some(99_000), Some(T0)),
            Entry::dir("empty", None),
        ],
    );
    fs.dir("/w/src", vec![Entry::file("main.rs", Some(512), Some(T0))]);
    fs.dir("/w/Docs/empty", vec![]);
    fs.dir("/", vec![Entry::dir("w", None)]);
    fs
}

pub struct Harness {
    pub app: App,
    pub fs: FakeFs,
    pub hits: HitMap,
    /// Effects the core asked for that only an operating system can perform.
    pub outbox: Vec<Effect>,
    /// The folders a watch for changes was asked for, in order. Filed apart
    /// from `outbox`: a watch is asked for on every arrival, and nearly every
    /// test would otherwise have to say it is not looking at them.
    pub watches: Vec<PathBuf>,
    /// Computational effects not yet performed. `pump` drains it; tests that care
    /// about ordering take from it by hand.
    pub queue: Vec<Effect>,
    pub now: i64,
}

impl Harness {
    pub fn start(fs: FakeFs, dir: &str) -> Harness {
        Harness::start_with(fs, dir, Metadata::default(), (1180.0, 720.0))
    }

    pub fn start_with(fs: FakeFs, dir: &str, meta: Metadata, size: (f32, f32)) -> Harness {
        let places = vec![
            Place { label: "Workspace".into(), path: PathBuf::from("/w") },
            Place { label: "Docs".into(), path: PathBuf::from("/w/Docs") },
        ];
        Harness::start_from(fs, Config { start: PathBuf::from(dir), places, meta, now_ms: T0, size })
    }

    /// Start from a configuration made by hand, for tests about what a
    /// configuration may contain.
    pub fn start_from(fs: FakeFs, cfg: Config) -> Harness {
        let (app, fx) = App::new(cfg);
        let mut h = Harness {
            app,
            fs,
            hits: HitMap::default(),
            outbox: Vec::new(),
            watches: Vec::new(),
            queue: Vec::new(),
            now: T0,
        };
        h.accept(fx);
        h.pump();
        h
    }

    /// File the effects of one step: computational ones queue, watch
    /// requests are written down, the rest go out.
    pub fn accept(&mut self, fx: Vec<Effect>) {
        for e in fx {
            match e {
                Effect::Load { .. } | Effect::Reorder { .. } => self.queue.push(e),
                Effect::Watch { dir } => self.watches.push(dir),
                other => self.outbox.push(other),
            }
        }
    }

    /// Perform one queued effect and return the event it produced, undelivered.
    pub fn perform_next(&mut self) -> Event {
        let effect = self.queue.remove(0);
        match perform(effect, &self.fs, &Cancel::new()) {
            Ok(ev) => ev,
            Err(e) => panic!("{e:?} is not a computational effect"),
        }
    }

    pub fn deliver(&mut self, ev: Event) {
        let fx = self.app.event(ev);
        self.accept(fx);
    }

    /// Run until nothing is left to do, then lay out a frame.
    pub fn pump(&mut self) {
        while !self.queue.is_empty() {
            let ev = self.perform_next();
            self.deliver(ev);
        }
        self.frame();
    }

    /// Lay out a frame, remember its hit map, and return every text in it.
    pub fn frame(&mut self) -> Vec<String> {
        let mut m = FixedMeasure;
        let (scene, hits) = build(&self.app, &Theme::dark(), &mut m, &Frame::default());
        let texts = scene.texts().map(str::to_string).collect();
        self.hits = hits;
        texts
    }

    /// How many drawing commands the current frame takes.
    pub fn draw_count(&self) -> (usize, usize) {
        let mut m = FixedMeasure;
        let (scene, hits) = build(&self.app, &Theme::dark(), &mut m, &Frame::default());
        let texts = scene.cmds.iter().filter(|c| matches!(c, DrawCmd::Text { .. })).count();
        (scene.cmds.len() + hits.len(), texts)
    }

    /// Deliver one input event and file its effects, without performing them
    /// and without laying out a new frame.
    pub fn accept_input(&mut self, ev: InputEvent) {
        let fx = self.app.input(&ev, &self.hits);
        self.accept(fx);
    }

    /// Advance the clock and deliver the per-frame tick.
    pub fn tick(&mut self, ms: i64) {
        self.now += ms;
        self.accept_input(InputEvent::Tick { now_ms: self.now });
    }

    pub fn key(&mut self, mods: Mods, key: Key) {
        self.accept_input(InputEvent::Key { key, mods, repeat: false });
        self.pump();
    }

    /// Run a command by name, as the palette or a button would.
    pub fn run_command(&mut self, cmd: Command) {
        let fx = self.app.run(cmd);
        self.accept(fx);
        self.pump();
    }

    pub fn press(&mut self, key: Key) {
        self.key(Mods::NONE, key);
    }

    /// A key press whose effects are left queued, for tests about what happens
    /// before the work completes.
    pub fn key_no_pump(&mut self, mods: Mods, key: Key) {
        self.accept_input(InputEvent::Key { key, mods, repeat: false });
        self.frame();
    }

    pub fn text(&mut self, s: &str) {
        self.accept_input(InputEvent::Text(s.to_string()));
        self.pump();
    }

    pub fn click_at(&mut self, pos: Point, mods: Mods) {
        self.accept_input(InputEvent::PointerMove { pos });
        self.accept_input(InputEvent::PointerDown { pos, button: PointerButton::Primary, mods });
        self.accept_input(InputEvent::PointerUp { pos, button: PointerButton::Primary });
        self.pump();
    }

    /// Click the middle of whatever region means `hit` in the current frame.
    pub fn click(&mut self, hit: Hit) {
        self.click_with(hit, Mods::NONE);
    }

    pub fn click_with(&mut self, hit: Hit, mods: Mods) {
        let r = self.hits.rect_of(hit).unwrap_or_else(|| panic!("{hit:?} is not on screen"));
        self.click_at(Point::new(r.center_x(), r.center_y()), mods);
    }

    pub fn button(&mut self, button: PointerButton, pos: Point) {
        self.accept_input(InputEvent::PointerDown { pos, button, mods: Mods::NONE });
        self.accept_input(InputEvent::PointerUp { pos, button });
        self.pump();
    }

    pub fn wheel(&mut self, dy: f32) {
        self.accept_input(InputEvent::Wheel { dy });
        self.frame();
    }

    pub fn resize(&mut self, w: f32, h: f32) {
        self.accept_input(InputEvent::Resize { w, h });
        self.frame();
    }

    /// Names of the rows currently displayed, in order.
    pub fn names(&self) -> Vec<String> {
        let m = self.app.model();
        (0..m.len()).filter_map(|i| m.row(i)).map(|r| r.name.clone()).collect()
    }

    /// Names of the selected rows, in display order.
    pub fn selected(&self) -> Vec<String> {
        let m = self.app.model();
        self.app.selection().iter().filter_map(|i| m.row(i)).map(|r| r.name.clone()).collect()
    }

    pub fn lead(&self) -> Option<String> {
        let m = self.app.model();
        self.app.selection().lead().and_then(|i| m.row(i)).map(|r| r.name.clone())
    }

    pub fn at(&self, path: &str) -> bool {
        self.app.dir() == Path::new(path)
    }
}
