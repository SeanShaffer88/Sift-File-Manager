//! The adapter against a real `egui::Context`, with no window and no GPU.
//!
//! Everything a frame does short of putting pixels on a screen happens here:
//! egui's own input processing, its fonts, its shape list. What these tests cannot
//! see is the rasterised result; that needs a device.

use egui::{pos2, vec2, Event, FullOutput, Modifiers, RawInput, Shape, ViewportId};
use sift_core::command::Command;
use sift_core::driver::{Backend, Driver};
use sift_core::effects::perform;
use sift_core::entry::{Entry, Listing};
use sift_core::layout::ROW_H;
use sift_core::meta::Metadata;
use sift_core::ops::{Request, TransferKind};
use sift_core::ports::{Cancel, ScanError, Scanner};
use sift_core::scene::Hit;
use sift_core::state::{Config, Effect, Event as CoreEvent, Load, Mode, Place};
use sift_render_egui::Frontend;
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const T0: i64 = 1_796_116_545_509;
const SIZE: egui::Vec2 = vec2(1180.0, 720.0);

// ---- an in-memory file system ----------------------------------------------------

#[derive(Default)]
struct MemFs {
    dirs: HashMap<PathBuf, Vec<Entry>>,
}

impl Scanner for MemFs {
    fn scan(&self, dir: &Path, _cancel: &Cancel) -> Result<Listing, ScanError> {
        match self.dirs.get(dir) {
            Some(entries) => Ok(Listing { dir: dir.to_path_buf(), entries: entries.clone(), unreadable: 0 }),
            None => Err(ScanError::NotFound { path: dir.to_path_buf() }),
        }
    }
}

/// Does the work inside `submit` and holds the answer until `poll`.
struct Inline {
    fs: MemFs,
    done: VecDeque<CoreEvent>,
}

impl Backend for Inline {
    fn name(&self) -> &'static str {
        "inline"
    }

    fn submit(&mut self, effect: Effect) -> Option<Effect> {
        match perform(effect, &self.fs, &Cancel::new()) {
            Ok(event) => {
                self.done.push_back(event);
                None
            }
            Err(other) => Some(other),
        }
    }

    fn poll(&mut self) -> Option<CoreEvent> {
        self.done.pop_front()
    }
}

/// Takes what the platform layer would take, and keeps it to be looked at.
/// It never answers: these tests are about what was asked for.
struct Recorder(Arc<Mutex<Vec<Effect>>>);

impl Backend for Recorder {
    fn name(&self) -> &'static str {
        "recorder"
    }

    fn submit(&mut self, effect: Effect) -> Option<Effect> {
        match effect {
            Effect::ReadClipboard
            | Effect::ReadClipboardFiles
            | Effect::CopyText(_)
            | Effect::CopyFiles { .. }
            | Effect::FileOp { .. }
            | Effect::Trash { .. } => {
                self.0.lock().expect("recorder lock").push(effect);
                None
            }
            other => Some(other),
        }
    }

    fn poll(&mut self) -> Option<CoreEvent> {
        None
    }
}

fn sample() -> MemFs {
    let mut fs = MemFs::default();
    fs.dirs.insert(
        PathBuf::from("/w"),
        vec![
            Entry::dir("Docs", Some(T0 - 9_000_000)),
            Entry::dir("src", Some(T0 - 90_000)),
            Entry::file("a2.rs", Some(4096), None),
            Entry::file("a10.rs", Some(20), Some(T0 - 1_000)),
            Entry::file("b.txt", Some(300), Some(T0 - 5_000)),
            Entry::file("notes.md", Some(2048), Some(T0 - 86_400_000)),
            Entry::file("photo.png", Some(5_000_000), Some(T0 - 3_600_000)),
            Entry::file("bundle.zip", Some(123_456_789), Some(T0 - 40_000_000)),
            Entry::file("report.pdf", Some(88_000), Some(T0 - 700_000_000)),
        ],
    );
    fs.dirs.insert(PathBuf::from("/w/src"), vec![Entry::file("main.rs", Some(512), Some(T0))]);
    fs.dirs.insert(PathBuf::from("/w/Docs"), Vec::new());
    fs
}

fn many(n: usize) -> MemFs {
    let mut fs = MemFs::default();
    let entries = (0..n).map(|i| Entry::file(&format!("file-{i:05}.txt"), Some(i as u64), Some(T0))).collect();
    fs.dirs.insert(PathBuf::from("/w"), entries);
    fs
}

// ---- a window that is not there ------------------------------------------------------

struct Rig {
    ctx: egui::Context,
    front: Frontend,
    driver: Driver,
    now: i64,
    time: f64,
    size: egui::Vec2,
    held: Modifiers,
    /// Files from another program held over the window, as the window layer
    /// reports them: every frame, for as long as they are there.
    hovered: Vec<egui::HoveredFile>,
    /// Files let go of over the window, reported in one frame and no more.
    dropped: Vec<egui::DroppedFile>,
}

impl Rig {
    fn new(fs: MemFs) -> Rig {
        Rig::at(fs, "/w")
    }

    fn at(fs: MemFs, dir: &str) -> Rig {
        Rig::with(fs, dir, Vec::new())
    }

    /// A rig whose requests to the system are recorded where the test can
    /// read them.
    fn recording(fs: MemFs) -> (Rig, Arc<Mutex<Vec<Effect>>>) {
        let asked = Arc::new(Mutex::new(Vec::new()));
        (Rig::with(fs, "/w", vec![Box::new(Recorder(Arc::clone(&asked)))]), asked)
    }

    fn with(fs: MemFs, dir: &str, more: Vec<Box<dyn Backend>>) -> Rig {
        let ctx = egui::Context::default();
        Frontend::configure(&ctx);
        let mut backends: Vec<Box<dyn Backend>> = vec![Box::new(Inline { fs, done: VecDeque::new() })];
        backends.extend(more);
        let driver = Driver::new(
            Config {
                start: PathBuf::from(dir),
                places: vec![Place { label: "Workspace".into(), path: PathBuf::from("/w") }],
                meta: Metadata::default(),
                now_ms: T0,
                size: (SIZE.x, SIZE.y),
            },
            backends,
        );
        let mut rig = Rig {
            ctx,
            front: Frontend::default(),
            driver,
            now: T0,
            time: 0.0,
            size: SIZE,
            held: Modifiers::NONE,
            hovered: Vec::new(),
            dropped: Vec::new(),
        };
        // The first frame delivers the listing; the second draws it settled.
        rig.frame(Vec::new());
        rig.frame(Vec::new());
        rig
    }

    /// One frame with the given events, 16 ms after the last.
    fn frame(&mut self, events: Vec<Event>) -> FullOutput {
        self.now += 16;
        self.time += 0.016;
        let raw = RawInput {
            screen_rect: Some(egui::Rect::from_min_size(pos2(0.0, 0.0), self.size)),
            time: Some(self.time),
            modifiers: self.held,
            events,
            focused: true,
            hovered_files: self.hovered.clone(),
            dropped_files: std::mem::take(&mut self.dropped),
            ..Default::default()
        };
        let (front, driver, now) = (&mut self.front, &mut self.driver, self.now);
        self.ctx.run(raw, |ctx| {
            front.frame(ctx, driver, now);
        })
    }

    fn press(&mut self, key: egui::Key, modifiers: Modifiers) -> FullOutput {
        self.held = modifiers;
        let down = Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers };
        let up = Event::Key { key, physical_key: None, pressed: false, repeat: false, modifiers };
        let out = self.frame(vec![down, up]);
        self.held = Modifiers::NONE;
        out
    }

    fn type_text(&mut self, text: &str) {
        self.frame(vec![Event::Text(text.to_string())]);
    }

    fn click(&mut self, hit: Hit) {
        let r = self.driver.hits().rect_of(hit).unwrap_or_else(|| panic!("{hit:?} is not on screen"));
        let pos = pos2(r.center_x(), r.center_y());
        let button = egui::PointerButton::Primary;
        self.frame(vec![
            Event::PointerMoved(pos),
            Event::PointerButton { pos, button, pressed: true, modifiers: Modifiers::NONE },
            Event::PointerButton { pos, button, pressed: false, modifiers: Modifiers::NONE },
        ]);
    }

    fn centre(&self, hit: Hit) -> egui::Pos2 {
        let r = self.driver.hits().rect_of(hit).unwrap_or_else(|| panic!("{hit:?} is not on screen"));
        pos2(r.center_x(), r.center_y())
    }

    /// The primary button goes down on `from` and the pointer is carried to
    /// `to`, a frame for each, the button still down.
    fn drag(&mut self, from: Hit, to: egui::Pos2) -> FullOutput {
        let pos = self.centre(from);
        let button = egui::PointerButton::Primary;
        self.frame(vec![
            Event::PointerMoved(pos),
            Event::PointerButton { pos, button, pressed: true, modifiers: Modifiers::NONE },
        ]);
        // A drag takes a moment. One that ends sooner than this is taken for
        // a hand that slipped during a click, and puts nothing down.
        self.now += 400;
        self.frame(vec![Event::PointerMoved(to)])
    }

    /// The primary button comes up at `pos`, with `self.held` held.
    fn release(&mut self, pos: egui::Pos2) -> FullOutput {
        let button = egui::PointerButton::Primary;
        self.frame(vec![Event::PointerButton { pos, button, pressed: false, modifiers: self.held }])
    }

    /// A right-click, as the window layer reports one.
    fn right_click(&mut self, pos: egui::Pos2) -> FullOutput {
        let button = egui::PointerButton::Secondary;
        self.frame(vec![
            Event::PointerMoved(pos),
            Event::PointerButton { pos, button, pressed: true, modifiers: Modifiers::NONE },
            Event::PointerButton { pos, button, pressed: false, modifiers: Modifiers::NONE },
        ])
    }

    fn names(&self) -> Vec<String> {
        let m = self.driver.app().model();
        (0..m.len()).filter_map(|i| m.row(i)).map(|r| r.name.clone()).collect()
    }
}

const CTRL: Modifiers = Modifiers { alt: false, ctrl: true, shift: false, mac_cmd: false, command: true };
const CTRL_SHIFT: Modifiers = Modifiers { alt: false, ctrl: true, shift: true, mac_cmd: false, command: true };

fn texts(out: &FullOutput) -> Vec<String> {
    out.shapes
        .iter()
        .filter_map(|s| match &s.shape {
            Shape::Text(t) => Some(t.galley.text().to_string()),
            _ => None,
        })
        .collect()
}

fn repaint_delay(out: &FullOutput) -> Duration {
    out.viewport_output.get(&ViewportId::ROOT).expect("the root viewport reports").repaint_delay
}

// ---- painting ------------------------------------------------------------------------

#[test]
fn a_frame_draws_the_listing_as_shapes_and_nothing_else() {
    let mut rig = Rig::new(sample());
    assert!(matches!(rig.driver.app().load(), Load::Idle));
    let out = rig.frame(Vec::new());
    let drawn = texts(&out);
    for name in ["Docs", "src", "a2.rs", "a10.rs", "b.txt", "notes.md", "photo.png", "bundle.zip", "report.pdf"] {
        assert!(drawn.iter().any(|t| t == name), "{name} is not drawn; drew {drawn:?}");
    }
    // Sizes are formatted by the core, not by this crate.
    assert!(drawn.iter().any(|t| t == "4.0 KB"), "{drawn:?}");

    // Every shape is one of the three the scene can ask for: no egui widget
    // slipped a frame, a shadow or a background of its own into the picture.
    let (mut rects, mut lines, mut text) = (0, 0, 0);
    for s in &out.shapes {
        match &s.shape {
            Shape::Rect(_) => rects += 1,
            Shape::LineSegment { .. } => lines += 1,
            Shape::Text(_) => text += 1,
            other => panic!("unexpected shape from the adapter: {other:?}"),
        }
    }
    assert!(rects > 10 && lines > 0 && text > 20, "{rects} rects, {lines} lines, {text} texts");
}

#[test]
fn the_report_counts_what_was_drawn() {
    let mut rig = Rig::new(sample());
    let mut report = None;
    let (front, driver) = (&mut rig.front, &mut rig.driver);
    let raw = RawInput {
        screen_rect: Some(egui::Rect::from_min_size(pos2(0.0, 0.0), SIZE)),
        time: Some(1.0),
        ..Default::default()
    };
    let out = rig.ctx.run(raw, |ctx| report = Some(front.frame(ctx, driver, T0 + 100)));
    let report = report.expect("the frame ran");
    assert_eq!(report.painted.total(), out.shapes.len(), "one shape per drawing command");
    assert_eq!(report.painted.texts, texts(&out).len());
    assert_eq!(report.inputs, 1, "just the clock tick");
    assert_eq!(report.events, 0);
    assert!(!report.quit);
    assert!(report.cpu_ms >= 0.0 && report.cpu_ms.is_finite());
}

#[test]
fn text_is_clipped_to_the_cell_it_belongs_to() {
    let mut rig = Rig::new(sample());
    let out = rig.frame(Vec::new());
    let screen = egui::Rect::from_min_size(pos2(0.0, 0.0), SIZE);
    let mut narrowed = 0;
    for s in &out.shapes {
        assert!(screen.contains_rect(s.clip_rect), "a clip rectangle leaves the window: {:?}", s.clip_rect);
        if matches!(s.shape, Shape::Text(_)) && s.clip_rect != screen {
            narrowed += 1;
        }
    }
    assert!(narrowed > 20, "row text is clipped to its column; only {narrowed} runs were");
    // And shapes that are not text are never clipped tighter than the window.
    assert!(out.shapes.iter().filter(|s| !matches!(s.shape, Shape::Text(_))).all(|s| s.clip_rect == screen));
}

#[test]
fn every_character_the_interface_draws_exists_in_the_font() {
    // The shell this replaced drew nine glyphs egui's fonts do not contain, and
    // each showed as an empty box. This walks the interface through its states
    // and asks the font about every character that reaches the screen.
    let mut fs = sample();
    let long = "a name that is much too long for a narrow window to show the whole of.txt";
    fs.dirs.get_mut(Path::new("/w")).expect("the sample has /w").push(Entry::file(long, Some(1), Some(T0)));
    let mut rig = Rig::new(fs);
    let mut seen: Vec<String> = Vec::new();
    let mut collect = |out: &FullOutput| seen.extend(texts(out));

    collect(&rig.frame(Vec::new()));
    collect(&rig.press(egui::Key::F12, Modifiers::NONE)); // diagnostics
    for _ in 0..40 {
        collect(&rig.frame(Vec::new())); // long enough for a frame-time line
    }
    collect(&rig.press(egui::Key::H, CTRL)); // a status message
    collect(&rig.press(egui::Key::A, CTRL)); // a selection summary
    collect(&rig.press(egui::Key::K, CTRL)); // the palette, with every chord label
    rig.type_text("o");
    collect(&rig.frame(Vec::new()));
    collect(&rig.press(egui::Key::Escape, Modifiers::NONE));
    collect(&rig.press(egui::Key::F, CTRL)); // the filter
    rig.type_text("zzz");
    collect(&rig.frame(Vec::new())); // "no matches"
    collect(&rig.press(egui::Key::Escape, Modifiers::NONE));
    collect(&rig.press(egui::Key::Escape, Modifiers::NONE));
    let row = rig.driver.hits().rect_of(Hit::Row(1)).expect("a row is on screen");
    collect(&rig.right_click(pos2(row.center_x(), row.center_y()))); // the menu of a row
    collect(&rig.frame(Vec::new()));
    collect(&rig.press(egui::Key::Escape, Modifiers::NONE));
    let rows = rig.driver.app().metrics().rows;
    collect(&rig.right_click(pos2(rows.center_x(), rows.bottom() - 6.0))); // the menu of the folder
    collect(&rig.frame(Vec::new()));
    collect(&rig.press(egui::Key::Escape, Modifiers::NONE));
    rig.size = vec2(420.0, 300.0); // narrow: the long name is cut with an ellipsis
    collect(&rig.frame(Vec::new()));
    rig.size = SIZE;
    collect(&rig.press(egui::Key::L, CTRL)); // the address bar
    rig.type_text("/nowhere/at/all");
    collect(&rig.press(egui::Key::Enter, Modifiers::NONE));
    collect(&rig.frame(Vec::new())); // a failed load
    rig.size = vec2(420.0, 300.0); // and the same, narrow
    collect(&rig.frame(Vec::new()));

    assert!(seen.len() > 400, "the walk drew {} runs of text", seen.len());
    assert!(seen.iter().any(|t| t.contains('\u{2026}')), "an ellipsis was drawn somewhere");
    let font = egui::FontId::proportional(13.0);
    let mut missing: Vec<(char, String)> = Vec::new();
    rig.ctx.fonts(|fonts| {
        for text in &seen {
            for ch in text.chars() {
                if !fonts.has_glyph(&font, ch) && !missing.iter().any(|(c, _)| *c == ch) {
                    missing.push((ch, text.clone()));
                }
            }
        }
    });
    assert!(missing.is_empty(), "characters with no glyph (shown as boxes): {missing:?}");
}

// ---- input ---------------------------------------------------------------------------

#[test]
fn keys_reach_the_command_registry() {
    let mut rig = Rig::new(sample());
    rig.press(egui::Key::ArrowDown, Modifiers::NONE);
    rig.press(egui::Key::ArrowDown, Modifiers::NONE);
    assert_eq!(rig.driver.app().selection().lead(), Some(1));
    rig.press(egui::Key::Enter, Modifiers::NONE);
    rig.frame(Vec::new());
    assert_eq!(rig.driver.app().dir(), Path::new("/w/src"));
    assert_eq!(rig.names(), vec!["main.rs"]);
    rig.press(egui::Key::Backspace, Modifiers::NONE);
    rig.frame(Vec::new());
    assert_eq!(rig.driver.app().dir(), Path::new("/w"));
}

#[test]
fn typing_in_the_filter_narrows_the_list() {
    let mut rig = Rig::new(sample());
    rig.press(egui::Key::F, CTRL);
    assert!(matches!(rig.driver.app().mode(), Mode::Filter(_)));
    rig.type_text("a1");
    assert_eq!(rig.names(), vec!["a10.rs"]);
    rig.press(egui::Key::Backspace, Modifiers::NONE);
    assert_eq!(rig.names(), vec!["a2.rs", "a10.rs"]);
    rig.press(egui::Key::Escape, Modifiers::NONE);
    rig.press(egui::Key::Escape, Modifiers::NONE);
    assert_eq!(rig.names().len(), 9);
}

#[test]
fn paste_arrives_from_the_window_layer_and_lands_in_the_field() {
    let mut rig = Rig::new(sample());
    rig.press(egui::Key::L, CTRL);
    rig.held = CTRL;
    rig.frame(vec![Event::Paste("/w/src\r\n".to_string())]);
    rig.held = Modifiers::NONE;
    assert!(matches!(rig.driver.app().mode(), Mode::EditPath(f) if f.text() == "/w/src"));
    rig.press(egui::Key::Enter, Modifiers::NONE);
    rig.frame(Vec::new());
    assert_eq!(rig.driver.app().dir(), Path::new("/w/src"));
}

/// What the window layer delivers for Ctrl+V when the clipboard holds files
/// and no text: a frame with Ctrl held and nothing in it, and then the key
/// coming up. `ctrl_first` is the order the two keys were let go of.
fn swallowed_paste(rig: &mut Rig, ctrl_first: bool) {
    let key = egui::Key::V;
    rig.held = CTRL;
    rig.frame(Vec::new()); // Ctrl goes down
    rig.frame(Vec::new()); // V goes down, and is not reported
    let at_release = if ctrl_first { Modifiers::NONE } else { CTRL };
    rig.held = at_release;
    if ctrl_first {
        rig.frame(Vec::new()); // Ctrl comes up
    }
    rig.frame(vec![Event::Key { key, physical_key: None, pressed: false, repeat: false, modifiers: at_release }]);
    rig.held = Modifiers::NONE;
    rig.frame(Vec::new());
}

#[test]
fn ctrl_v_with_only_files_on_the_clipboard_still_pastes() {
    // This is what copying in Explorer leaves on the clipboard, and without
    // the adapter noticing it the key would do nothing at all.
    for ctrl_first in [false, true] {
        let (mut rig, asked) = Rig::recording(sample());
        swallowed_paste(&mut rig, ctrl_first);
        assert_eq!(*asked.lock().expect("lock"), vec![Effect::ReadClipboardFiles], "Ctrl let go of first: {ctrl_first}");
    }

    // In a text field the same keys mean text, as they always have.
    let (mut rig, asked) = Rig::recording(sample());
    rig.press(egui::Key::L, CTRL);
    swallowed_paste(&mut rig, false);
    assert_eq!(*asked.lock().expect("lock"), vec![Effect::ReadClipboard]);
}

#[test]
fn a_paste_the_window_layer_did_report_is_not_delivered_twice() {
    // Text on the clipboard as well: the paste arrives at the press, and the
    // key coming up afterwards must not be taken for a second one.
    let (mut rig, asked) = Rig::recording(sample());
    rig.held = CTRL;
    rig.frame(vec![Event::Paste("some text".to_string())]);
    let up = Event::Key { key: egui::Key::V, physical_key: None, pressed: false, repeat: false, modifiers: CTRL };
    rig.frame(vec![up]);
    rig.held = Modifiers::NONE;
    rig.frame(Vec::new());
    // In the list a paste means the clipboard's files, whatever text came with it.
    assert_eq!(*asked.lock().expect("lock"), vec![Effect::ReadClipboardFiles]);

    // Typing the letter is not a paste, with or without Ctrl having been near.
    let (mut rig, asked) = Rig::recording(sample());
    rig.held = CTRL;
    rig.frame(Vec::new());
    rig.held = Modifiers::NONE;
    rig.press(egui::Key::V, Modifiers::NONE);
    assert!(asked.lock().expect("lock").is_empty());
}

#[test]
fn copying_cutting_and_deleting_reach_the_system_as_files() {
    let (mut rig, asked) = Rig::recording(sample());
    rig.press(egui::Key::ArrowDown, Modifiers::NONE);
    rig.press(egui::Key::ArrowDown, Modifiers::NONE);
    rig.press(egui::Key::ArrowDown, Modifiers::NONE);
    assert_eq!(rig.driver.app().selection().lead(), Some(2));
    let selected = PathBuf::from("/w").join(&rig.names()[2]);

    // Ctrl+C and Ctrl+X reach egui as bare `Copy` and `Cut`, with no key.
    rig.held = CTRL;
    rig.frame(vec![Event::Copy]);
    rig.frame(vec![Event::Cut]);
    rig.held = Modifiers::NONE;
    rig.press(egui::Key::Delete, Modifiers::NONE);
    let asked = asked.lock().expect("lock");
    assert_eq!(asked.len(), 3, "{asked:?}");
    assert_eq!(asked[0], Effect::CopyFiles { paths: vec![selected.clone()], cut: false });
    assert_eq!(asked[1], Effect::CopyFiles { paths: vec![selected.clone()], cut: true });
    assert!(matches!(&asked[2], Effect::Trash { paths, .. } if *paths == vec![selected.clone()]), "{:?}", asked[2]);
}

#[test]
fn the_swallowed_copy_shortcut_still_copies_the_path() {
    // Ctrl+Shift+C reaches egui as a bare `Copy` with no key event. With no
    // clipboard backend attached here, the proof that it was understood is the
    // specific refusal.
    let mut rig = Rig::new(sample());
    rig.held = CTRL_SHIFT;
    rig.frame(vec![Event::Copy]);
    rig.held = Modifiers::NONE;
    let status = rig.driver.app().status().expect("copying was attempted").text.clone();
    assert_eq!(status, "Copy failed: no clipboard backend is attached");
}

#[test]
fn a_click_selects_and_a_double_click_opens() {
    let mut rig = Rig::new(sample());
    rig.click(Hit::Row(4));
    assert_eq!(rig.driver.app().selection().lead(), Some(4));
    assert_eq!(rig.driver.app().selection().count(), 1);
    rig.click(Hit::Row(1));
    rig.click(Hit::Row(1));
    rig.frame(Vec::new());
    assert_eq!(rig.driver.app().dir(), Path::new("/w/src"));
}

#[test]
fn a_right_click_reaches_the_core_and_the_menu_it_opens_is_drawn_and_answers() {
    let (mut rig, asked) = Rig::recording(sample());
    let row = rig.driver.hits().rect_of(Hit::Row(3)).expect("row 3 is on screen");
    rig.right_click(pos2(row.center_x(), row.center_y()));
    let out = rig.frame(Vec::new());
    let Mode::Menu(menu) = rig.driver.app().mode() else {
        panic!("a right-click opened no menu: {:?}", rig.driver.app().mode());
    };
    let copy = menu.items.iter().position(|item| item.command == Command::Copy).expect("the menu offers Copy");
    let drawn = texts(&out);
    for expected in ["Open", "Rename", "F2", "Delete to the Recycle Bin", "Del", "Ctrl+C", "Paste into w"] {
        assert!(drawn.iter().any(|t| t == expected), "{expected:?} is missing from {drawn:?}");
    }
    assert_eq!(rig.driver.app().selection().lead(), Some(3), "the row pointed at is the selection");
    assert_eq!(rig.driver.app().selection().count(), 1);

    // An entry answers to a click, and what it asks for is what its key asks.
    rig.click(Hit::MenuItem(copy));
    rig.frame(Vec::new());
    assert_eq!(rig.driver.app().mode(), &Mode::Browse);
    let selected = PathBuf::from("/w").join(&rig.names()[3]);
    assert_eq!(*asked.lock().expect("lock"), vec![Effect::CopyFiles { paths: vec![selected], cut: false }]);
}

// ---- dragging ------------------------------------------------------------------------

/// The one transfer the recorder was handed.
fn the_transfer(asked: &Arc<Mutex<Vec<Effect>>>) -> (TransferKind, Vec<PathBuf>, PathBuf) {
    match asked.lock().expect("lock").as_slice() {
        [Effect::FileOp { request: Request::Transfer { kind, sources, dest }, .. }] => {
            (*kind, sources.clone(), dest.clone())
        }
        other => panic!("expected one transfer, got {other:?}"),
    }
}

#[test]
fn a_drag_reaches_the_core_and_letting_go_over_a_folder_asks_for_the_move() {
    // /w shows Docs, src, a2.rs, a10.rs, b.txt and more.
    let (mut rig, asked) = Rig::recording(sample());
    let docs = rig.centre(Hit::Row(0));
    let out = rig.drag(Hit::Row(4), docs);
    assert!(matches!(rig.driver.app().mode(), Mode::Drag(_)), "{:?}", rig.driver.app().mode());
    assert_eq!(out.platform_output.cursor_icon, egui::CursorIcon::Default, "over a folder it can be let go of");
    let out = rig.frame(Vec::new());
    assert!(texts(&out).iter().any(|t| t == "Move b.txt to Docs"), "{:?}", texts(&out));

    // Over a file it cannot, and the pointer says so.
    let file = rig.centre(Hit::Row(3));
    let out = rig.frame(vec![Event::PointerMoved(file)]);
    assert_eq!(out.platform_output.cursor_icon, egui::CursorIcon::NoDrop);
    assert!(asked.lock().expect("lock").is_empty(), "nothing is asked for until it is let go of");

    rig.frame(vec![Event::PointerMoved(docs)]);
    rig.release(docs);
    assert_eq!(rig.driver.app().mode(), &Mode::Browse);
    assert_eq!(the_transfer(&asked), (TransferKind::Move, vec![PathBuf::from("/w/b.txt")], PathBuf::from("/w/Docs")));
}

#[test]
fn ctrl_pressed_during_a_drag_makes_it_a_copy_without_the_pointer_moving() {
    let (mut rig, asked) = Rig::recording(sample());
    let docs = rig.centre(Hit::Row(0));
    rig.drag(Hit::Row(4), docs);
    // A modifier key alone is no event of its own: all that changes is what
    // the frame says is held.
    rig.held = CTRL;
    let out = rig.frame(Vec::new());
    assert!(texts(&out).iter().any(|t| t == "Copy b.txt to Docs"), "{:?}", texts(&out));
    rig.release(docs);
    assert_eq!(the_transfer(&asked), (TransferKind::Copy, vec![PathBuf::from("/w/b.txt")], PathBuf::from("/w/Docs")));
}

#[test]
fn what_is_held_when_the_button_comes_up_is_what_counts() {
    // Ctrl let go of in the same frame as the button, after it: the frame
    // says nothing is held, and the release says Ctrl was.
    let (mut rig, asked) = Rig::recording(sample());
    let docs = rig.centre(Hit::Row(0));
    rig.drag(Hit::Row(4), docs);
    let button = egui::PointerButton::Primary;
    rig.frame(vec![Event::PointerButton { pos: docs, button, pressed: false, modifiers: CTRL }]);
    assert_eq!(the_transfer(&asked).0, TransferKind::Copy);
    // And the application is told again that nothing is held, so the next
    // drag does not begin as a copy.
    rig.frame(Vec::new());
    assert_eq!(rig.driver.app().mods(), sift_core::input::Mods::NONE);
}

#[test]
fn losing_the_window_during_a_drag_moves_nothing() {
    let (mut rig, asked) = Rig::recording(sample());
    let docs = rig.centre(Hit::Row(0));
    rig.drag(Hit::Row(4), docs);
    // The pointer is still moving over the folder in the frame the window is
    // lost in. A release made up there would be a drop into it.
    rig.frame(vec![Event::PointerMoved(pos2(docs.x + 3.0, docs.y)), Event::WindowFocused(false)]);
    assert_eq!(rig.driver.app().mode(), &Mode::Browse, "the drag was let go of");
    assert!(asked.lock().expect("lock").is_empty(), "and not over the folder the pointer was on");
    // The release, if it arrives after all, finds nothing to put down.
    rig.frame(vec![Event::WindowFocused(true)]);
    rig.release(docs);
    assert!(asked.lock().expect("lock").is_empty());
}

#[test]
fn a_drag_held_at_the_bottom_of_the_list_keeps_the_frames_coming_and_the_list_moving() {
    let mut rig = Rig::new(many(200));
    let rows = rig.driver.app().metrics().rows;
    let edge = pos2(rows.center_x(), rows.bottom() - 4.0);
    let out = rig.drag(Hit::Row(2), edge);
    assert!(matches!(rig.driver.app().mode(), Mode::Drag(_)));
    assert!(repaint_delay(&out) <= Duration::from_millis(60), "{:?}", repaint_delay(&out));
    let before = rig.driver.app().scroll();
    let out = rig.frame(Vec::new());
    let after = rig.driver.app().scroll();
    assert!(after > before, "the list moved with no input at all: {before} then {after}");
    assert!(repaint_delay(&out) <= Duration::from_millis(60));

    // Away from the edge the list stops and the window goes back to sleep.
    rig.frame(vec![Event::PointerMoved(pos2(rows.center_x(), rows.center_y()))]);
    let stopped = rig.driver.app().scroll();
    rig.frame(Vec::new());
    let out = rig.frame(Vec::new());
    assert_eq!(rig.driver.app().scroll(), stopped);
    assert_eq!(repaint_delay(&out), Duration::MAX);
}

#[test]
fn files_let_go_of_from_another_program_are_copied_into_the_folder_on_screen() {
    let (mut rig, asked) = Rig::recording(sample());
    let from = |name: &str| PathBuf::from("/elsewhere").join(name);
    rig.hovered = vec![
        egui::HoveredFile { path: Some(from("one.txt")), ..Default::default() },
        egui::HoveredFile { path: Some(from("two.txt")), ..Default::default() },
    ];
    rig.frame(Vec::new());
    let out = rig.frame(Vec::new());
    assert!(texts(&out).iter().any(|t| t == "Drop to copy 2 items into w"), "{:?}", texts(&out));
    assert!(asked.lock().expect("lock").is_empty());

    rig.hovered.clear();
    rig.dropped = vec![
        egui::DroppedFile { path: Some(from("one.txt")), ..Default::default() },
        egui::DroppedFile { path: Some(from("two.txt")), ..Default::default() },
    ];
    rig.frame(Vec::new());
    let out = rig.frame(Vec::new());
    assert!(!texts(&out).iter().any(|t| t.starts_with("Drop to copy")));
    assert_eq!(the_transfer(&asked), (TransferKind::Copy, vec![from("one.txt"), from("two.txt")], PathBuf::from("/w")));
    // Reported once, copied once.
    rig.frame(Vec::new());
    assert_eq!(asked.lock().expect("lock").len(), 1);
}

#[test]
fn files_carried_over_the_window_and_away_again_leave_nothing_behind() {
    let (mut rig, asked) = Rig::recording(sample());
    rig.hovered = vec![egui::HoveredFile { path: Some(PathBuf::from("/elsewhere/one.txt")), ..Default::default() }];
    rig.frame(Vec::new());
    assert_eq!(rig.driver.app().incoming(), 1);
    rig.hovered.clear();
    rig.frame(Vec::new());
    let out = rig.frame(Vec::new());
    assert_eq!(rig.driver.app().incoming(), 0);
    assert!(!texts(&out).iter().any(|t| t.starts_with("Drop to copy")));
    assert!(asked.lock().expect("lock").is_empty());
}

#[test]
fn the_wheel_scrolls_three_rows_a_notch() {
    let mut rig = Rig::new(many(500));
    assert_eq!(rig.driver.app().scroll(), 0.0);
    let notch = |y: f32| Event::MouseWheel { unit: egui::MouseWheelUnit::Line, delta: vec2(0.0, y), modifiers: Modifiers::NONE };
    rig.frame(vec![notch(-1.0)]);
    assert_eq!(rig.driver.app().scroll(), f64::from(3.0 * ROW_H));
    rig.frame(vec![notch(-1.0), notch(-1.0)]);
    assert_eq!(rig.driver.app().scroll(), f64::from(9.0 * ROW_H));
    rig.frame(vec![notch(1.0)]);
    assert_eq!(rig.driver.app().scroll(), f64::from(6.0 * ROW_H));
    // Only the rows in view are drawn, however long the list.
    let out = rig.frame(Vec::new());
    let rows = texts(&out).iter().filter(|t| t.starts_with("file-")).count();
    assert!((20..=30).contains(&rows), "{rows} rows drawn for a 720 px window");
}

#[test]
fn a_new_window_size_reaches_the_layout() {
    let mut rig = Rig::new(sample());
    assert_eq!(rig.driver.app().metrics().window.w, 1180.0);
    rig.size = vec2(640.0, 480.0);
    let out = rig.frame(Vec::new());
    let m = rig.driver.app().metrics();
    assert_eq!((m.window.w, m.window.h), (640.0, 480.0));
    let screen = egui::Rect::from_min_size(pos2(0.0, 0.0), rig.size);
    assert!(out.shapes.iter().all(|s| screen.contains_rect(s.clip_rect)));
}

// ---- what the window is told to do next ----------------------------------------------------

#[test]
fn an_idle_window_is_not_asked_to_repaint() {
    let mut rig = Rig::new(sample());
    // egui asks for one more frame after any frame that had events; let it.
    rig.frame(Vec::new());
    let out = rig.frame(Vec::new());
    assert_eq!(repaint_delay(&out), Duration::MAX, "nothing is animating, so nothing is redrawn");
}

#[test]
fn a_blinking_caret_asks_for_a_repaint_at_its_next_flip() {
    let mut rig = Rig::new(sample());
    rig.press(egui::Key::L, CTRL);
    rig.frame(Vec::new());
    let out = rig.frame(Vec::new());
    let delay = repaint_delay(&out);
    let expected = 530 - rig.now.rem_euclid(530);
    assert_eq!(delay, Duration::from_millis(expected.unsigned_abs()), "not sooner, not a busy loop");
}

#[test]
fn a_caret_costs_one_frame_per_blink() {
    // Drive the context the way a window does: sleep for as long as egui says,
    // then draw. Over ten seconds a caret flips about nineteen times, and that
    // is how many frames it should take — not six hundred.
    let mut rig = Rig::new(sample());
    rig.press(egui::Key::L, CTRL);
    rig.frame(Vec::new());
    let mut out = rig.frame(Vec::new());
    let (mut elapsed, mut frames, mut flips) = (0i64, 0u32, 0u32);
    let mut phase = rig.now.div_euclid(530) & 1;
    while elapsed < 10_000 {
        // Bounded, so that a regression fails instead of spinning: a window
        // asked to repaint at once still takes real time to do it.
        assert!(frames < 5_000, "{frames} frames in {elapsed} ms: the window is being redrawn continuously");
        let delay = repaint_delay(&out);
        assert!(delay < Duration::from_secs(1), "the caret must keep waking the window");
        // Round up to the clock's resolution, and never less than a millisecond.
        let whole = i64::try_from(delay.as_millis()).expect("a short delay");
        let step = (whole + i64::from(delay.subsec_nanos() % 1_000_000 != 0)).max(1);
        rig.now += step - 16; // `frame` adds its own 16 ms
        elapsed += step;
        out = rig.frame(Vec::new());
        frames += 1;
        let now_phase = rig.now.div_euclid(530) & 1;
        if now_phase != phase {
            flips += 1;
            phase = now_phase;
        }
    }
    let periods = elapsed / 530;
    assert!((i64::from(flips) - periods).abs() <= 1, "{flips} flips in {elapsed} ms");
    assert_eq!(frames, flips, "every frame drawn showed a change, and no change was missed");
}

#[test]
fn quitting_closes_the_window() {
    let mut rig = Rig::new(sample());
    let out = rig.press(egui::Key::Q, CTRL);
    let commands = &out.viewport_output.get(&ViewportId::ROOT).expect("root").commands;
    assert!(commands.iter().any(|c| matches!(c, egui::ViewportCommand::Close)), "{commands:?}");
}

#[test]
fn the_pointer_becomes_an_i_beam_over_the_address_bar() {
    let mut rig = Rig::new(sample());
    let bar = rig.driver.hits().rect_of(Hit::PathBar).expect("the address bar is on screen");
    let out = rig.frame(vec![Event::PointerMoved(pos2(bar.right() - 4.0, bar.center_y()))]);
    assert_eq!(out.platform_output.cursor_icon, egui::CursorIcon::Text);
    let row = rig.driver.hits().rect_of(Hit::Row(0)).expect("a row is on screen");
    let out = rig.frame(vec![Event::PointerMoved(pos2(row.center_x(), row.center_y()))]);
    assert_eq!(out.platform_output.cursor_icon, egui::CursorIcon::Default);
}

#[test]
fn egui_does_not_zoom_behind_the_registry() {
    let mut rig = Rig::new(sample());
    let before = rig.ctx.zoom_factor();
    rig.press(egui::Key::Plus, CTRL);
    rig.press(egui::Key::Equals, CTRL);
    rig.press(egui::Key::Minus, CTRL);
    rig.frame(Vec::new());
    assert_eq!(rig.ctx.zoom_factor(), before, "Ctrl+Plus is not a Sift command, so it does nothing");
}

// ---- measuring ---------------------------------------------------------------------------

#[test]
fn widths_come_from_the_font_and_are_remembered() {
    let mut rig = Rig::new(sample());
    let (hits_before, misses_before) = rig.front.advances().stats();
    assert!(misses_before > 0, "the first frames had to ask the font");
    rig.frame(Vec::new());
    let (hits_after, misses_after) = rig.front.advances().stats();
    assert_eq!(misses_after, misses_before, "an unchanged frame asks the font nothing");
    assert!(hits_after > hits_before);
    assert!(rig.front.advances().len() < 200, "a small alphabet, not one entry per lookup");
}

#[test]
fn a_change_of_display_scale_forgets_the_old_widths() {
    let mut rig = Rig::new(sample());
    let (_, misses_before) = rig.front.advances().stats();
    rig.ctx.set_pixels_per_point(2.0);
    rig.frame(Vec::new());
    rig.frame(Vec::new());
    let (_, misses_after) = rig.front.advances().stats();
    assert!(misses_after > misses_before, "glyphs fit the pixel grid, so a new scale is measured again");
}

/// The display scales Windows offers up to 200%.
const SCALES: [f32; 5] = [1.0, 1.25, 1.5, 1.75, 2.0];

/// What is wrong with how crumb `i` was drawn, if anything.
///
/// Right means three things: the run of text under the crumb's own region of
/// the address bar is its label, letter for letter; and every glyph of it lies
/// inside that region, so the region's edge does not cut into it. That is as
/// near to "it can be read" as a test without pixels gets. The second half is
/// not idle: the layout places text by adding up the widths of its characters,
/// while egui sets it with kerning and on the pixel grid, so the two widths
/// are close and not equal.
fn crumb_fault(rig: &Rig, out: &FullOutput, i: usize) -> Option<String> {
    let label = &rig.driver.app().crumbs()[i].label;
    let Some(region) = rig.driver.hits().rect_of(Hit::Crumb(i)) else {
        return Some("has no region".to_string());
    };
    let region = egui::Rect::from_min_size(pos2(region.x, region.y), vec2(region.w, region.h));
    let same = |a: egui::Pos2, b: egui::Pos2| (a - b).length() < 0.01;
    // Only a crumb's label is clipped to exactly the crumb's region.
    let run = out.shapes.iter().find_map(|s| match &s.shape {
        Shape::Text(t) if same(s.clip_rect.min, region.min) && same(s.clip_rect.max, region.max) => {
            Some((t.galley.text().to_string(), t.visual_bounding_rect()))
        }
        _ => None,
    });
    match run {
        None => Some("nothing drawn".to_string()),
        Some((text, _)) if text != *label => Some(format!("drawn as {text:?}")),
        Some((_, ink)) if !region.contains_rect(ink) => Some(format!("its ink {ink:?} leaves its region {region:?}")),
        Some(_) => None,
    }
}

/// What the first Windows desktop to run this showed: a home folder on `C:`
/// with a gap in the address bar where `C:\` belongs. The crumb was there, as
/// wide as its label, and the label was not drawn. The core's fixed-width test
/// font cannot show this; the real one does, for some drives at some scales
/// and not for others, and `C:\` at 100% is one of them.
#[test]
fn the_address_bar_names_every_drive_at_every_display_scale() {
    let mut blank = Vec::new();
    for scale in SCALES {
        for letter in 'A'..='Z' {
            let root = format!("{letter}:\\");
            let mut fs = MemFs::default();
            fs.dirs.insert(PathBuf::from(&root), Vec::new());
            let mut rig = Rig::at(fs, &root);
            rig.ctx.set_pixels_per_point(scale);
            rig.frame(Vec::new());
            let out = rig.frame(Vec::new());
            assert_eq!(rig.driver.app().crumbs().len(), 1, "{root} is one crumb");
            assert_eq!(rig.driver.app().crumbs()[0].label, root);
            if let Some(fault) = crumb_fault(&rig, &out, 0) {
                blank.push(format!("{root} at {scale}: {fault}"));
            }
        }
    }
    assert!(blank.is_empty(), "the address bar has room and still did not draw: {blank:?}");
}

/// The same fault, with a longer name: the end went to an ellipsis although the
/// whole bar was free. With the released code `Desktop` was drawn `Deskt…` at
/// 100%, `AppData` was `AppD…`, and `bin` was not drawn at all.
#[test]
fn a_folder_keeps_its_whole_name_in_the_address_bar() {
    let names = [
        "Users", "Windows", "Program Files", "Desktop", "Documents", "Downloads", "Pictures", "Music", "Videos",
        "AppData", "Public", "Projects", "src", "Docs", "work", "code", "dev", "home", "usr", "etc", "var", "tmp",
        "bin",
    ];
    let mut wrong = Vec::new();
    for scale in SCALES {
        for name in names {
            // One name with no separator in it is one crumb on every system.
            let mut fs = MemFs::default();
            fs.dirs.insert(PathBuf::from(name), Vec::new());
            let mut rig = Rig::at(fs, name);
            rig.ctx.set_pixels_per_point(scale);
            rig.frame(Vec::new());
            let out = rig.frame(Vec::new());
            assert_eq!(rig.driver.app().crumbs().len(), 1, "{name} is one crumb");
            if let Some(fault) = crumb_fault(&rig, &out, 0) {
                wrong.push(format!("{name} at {scale}: {fault}"));
            }
        }
    }
    assert!(wrong.is_empty(), "names not drawn whole: {wrong:?}");
}

/// And for a trail of several crumbs: with room for all of them, each is drawn
/// whole, never shortened and never left out.
#[test]
fn a_trail_with_room_is_drawn_whole_at_every_display_scale() {
    let mut wrong = Vec::new();
    for scale in SCALES {
        let mut rig = Rig::at(sample(), "/w/src");
        rig.ctx.set_pixels_per_point(scale);
        rig.frame(Vec::new());
        let out = rig.frame(Vec::new());
        let crumbs = rig.driver.app().crumbs();
        assert_eq!(crumbs.len(), 3, "the root, w and src");
        for (i, crumb) in crumbs.iter().enumerate() {
            if let Some(fault) = crumb_fault(&rig, &out, i) {
                wrong.push(format!("{:?} at {scale}: {fault}", crumb.label));
            }
        }
    }
    assert!(wrong.is_empty(), "crumbs not drawn as they are named: {wrong:?}");
}

/// A folder whose rows hold the widest thing each narrow column has to show:
/// four digits of megabytes, two of minutes, and the longest word for a kind.
fn widest() -> MemFs {
    let mut fs = MemFs::default();
    fs.dirs.insert(
        PathBuf::from("/w"),
        vec![
            Entry::dir("Folder with a long enough name to be shortened", Some(T0 - 59 * 60_000)),
            Entry::file("film.mkv", Some(1023 * 1024 * 1024), Some(T0 - 11 * 30 * 86_400_000)),
            Entry::file("bundle.zip", Some(123_456_789), Some(T0 - 23 * 3_600_000)),
            Entry::file("photo.png", Some(1023 * 1024), Some(T0 - 29 * 86_400_000)),
            Entry::file("small.rs", Some(1023), Some(T0 - 1_000)),
        ],
    );
    fs
}

/// A size is drawn against the right of its column and clipped to it. With a
/// share of a narrow window that was less than the number is wide, and what
/// was cut off was its first digit: a file of 118 MB read `18 MB`, which looks
/// like a size and is the wrong one. The window can be made 420 wide, and half
/// of a laptop's screen is under 700.
#[test]
fn a_narrow_window_does_not_cut_into_a_size_a_date_or_a_kind() {
    let cells = [
        "\u{2014}", "1023 MB", "118 MB", "1023 KB", "1023 B", // sizes
        "59 min ago", "11 mo ago", "23 h ago", "29 d ago", "just now", // dates
        "Folder", "Image", "File", "Code", "Zip", // kinds
    ];
    let mut wrong = Vec::new();
    for scale in SCALES {
        for width in [420.0, 480.0, 559.0, 560.0, 620.0, 683.0, 760.0, 960.0, 1180.0] {
            let mut rig = Rig::new(widest());
            rig.ctx.set_pixels_per_point(scale);
            rig.size = vec2(width, 400.0);
            rig.frame(Vec::new());
            let out = rig.frame(Vec::new());
            let mut seen = 0;
            for s in &out.shapes {
                let Shape::Text(t) = &s.shape else { continue };
                let text = t.galley.text();
                if !cells.contains(&text) {
                    continue;
                }
                seen += 1;
                let ink = t.visual_bounding_rect();
                if ink.left() < s.clip_rect.left() - 0.01 || ink.right() > s.clip_rect.right() + 0.01 {
                    wrong.push(format!(
                        "{text:?} at {width} wide, scale {scale}: ink {:.1}..{:.1}, room {:.1}..{:.1}",
                        ink.left(),
                        ink.right(),
                        s.clip_rect.left(),
                        s.clip_rect.right()
                    ));
                }
            }
            // Five rows of three cells each; fewer means this looked at nothing.
            assert_eq!(seen, 15, "at {width} wide, scale {scale}: {:?}", texts(&out));
        }
    }
    assert!(wrong.is_empty(), "cut off: {wrong:#?}");
}

#[test]
fn frame_times_are_recorded_for_the_diagnostics_panel() {
    let mut rig = Rig::new(sample());
    for _ in 0..10 {
        rig.frame(Vec::new());
    }
    assert_eq!(rig.front.times().len(), 12, "two settling frames and ten more");
    rig.press(egui::Key::F12, Modifiers::NONE);
    for _ in 0..40 {
        rig.frame(Vec::new());
    }
    let out = rig.frame(Vec::new());
    let drawn = texts(&out);
    let line = drawn.iter().find(|t| t.starts_with("frame work median")).unwrap_or_else(|| panic!("no frame-time line in {drawn:?}"));
    // Fewer than 200 samples: the line must say so rather than print a tail figure.
    assert!(line.contains("p99 needs 200") && !line.contains("p99 0") , "{line}");
}
