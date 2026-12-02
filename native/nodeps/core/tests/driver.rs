//! The driver: the wire between the application and whatever performs its effects.

mod support;

use sift_core::command::Command;
use sift_core::driver::{Backend, Driver, Pumped, MAX_EVENTS_PER_PUMP};
use sift_core::effects::perform;
use sift_core::geom::Point;
use sift_core::input::{InputEvent, Key, Mods, PointerButton};
use sift_core::layout::Frame;
use sift_core::meta::Metadata;
use sift_core::ports::{Cancel, ClipboardError, ScanError, ShellError, ShellVerb};
use sift_core::scene::{Cursor, FixedMeasure, Hit};
use sift_core::state::{Config, Effect, Event, Level, Load, Mode};
use sift_core::theme::Theme;
use std::cell::RefCell;
use std::collections::VecDeque;
use std::io;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use support::{sample_fs, FakeFs, T0};

fn config(dir: &str) -> Config {
    Config {
        start: PathBuf::from(dir),
        places: Vec::new(),
        meta: Metadata::default(),
        now_ms: T0,
        size: (1180.0, 720.0),
    }
}

/// Lists and sorts against the in-memory tree. The work is done inside `submit`
/// and the answer is held until `poll`, which is the shape of the real workers
/// without the threads.
struct Inline {
    fs: Arc<FakeFs>,
    done: VecDeque<Event>,
}

impl Inline {
    fn boxed(fs: &Arc<FakeFs>) -> Box<dyn Backend> {
        Box::new(Inline { fs: Arc::clone(fs), done: VecDeque::new() })
    }
}

impl Backend for Inline {
    fn name(&self) -> &'static str {
        "inline"
    }

    fn submit(&mut self, effect: Effect) -> Option<Effect> {
        match perform(effect, self.fs.as_ref(), &Cancel::new()) {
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

/// Claims shell and clipboard effects and writes down what it was given.
struct Recorder {
    seen: Rc<RefCell<Vec<Effect>>>,
    done: VecDeque<Event>,
}

impl Backend for Recorder {
    fn name(&self) -> &'static str {
        "recorder"
    }

    fn submit(&mut self, effect: Effect) -> Option<Effect> {
        let answer = match &effect {
            Effect::Shell { verb, path } => {
                Event::ShellDone { verb: *verb, path: path.clone(), result: Err(ShellError::NoAssociation) }
            }
            Effect::CopyText(_) => Event::Copied(Ok(())),
            Effect::ReadClipboard => Event::Clipboard(Ok("from the clipboard".to_string())),
            _ => return Some(effect),
        };
        self.seen.borrow_mut().push(effect);
        self.done.push_back(answer);
        None
    }

    fn poll(&mut self) -> Option<Event> {
        self.done.pop_front()
    }
}

fn names(d: &Driver) -> Vec<String> {
    let m = d.app().model();
    (0..m.len()).filter_map(|i| m.row(i)).map(|r| r.name.clone()).collect()
}

fn lay_out(d: &mut Driver) -> Vec<String> {
    let mut measure = FixedMeasure;
    let scene = d.frame(&Theme::dark(), &mut measure, &Frame::default());
    scene.texts().map(str::to_string).collect()
}

fn status_text(d: &Driver) -> String {
    d.app().status().map(|s| s.text.clone()).unwrap_or_default()
}

#[test]
fn starting_asks_for_the_first_listing_and_pumping_delivers_it() {
    let fs = Arc::new(sample_fs());
    let mut d = Driver::new(config("/w"), vec![Inline::boxed(&fs)]);
    assert!(matches!(d.app().load(), Load::Loading { .. }), "nothing arrives until it is pumped");
    assert!(names(&d).is_empty());

    assert_eq!(d.pump(), Pumped { events: 1, more: false });
    assert!(matches!(d.app().load(), Load::Idle));
    assert_eq!(names(&d), vec!["Docs", "src", "a2.rs", "a10.rs", "b.txt", "notes.md"]);
    assert_eq!(d.pump(), Pumped { events: 0, more: false }, "and then there is nothing left");
}

#[test]
fn input_is_read_against_the_frame_that_was_drawn() {
    let fs = Arc::new(sample_fs());
    let mut d = Driver::new(config("/w"), vec![Inline::boxed(&fs)]);
    d.pump();
    let texts = lay_out(&mut d);
    assert!(texts.iter().any(|t| t == "notes.md"));

    // Double-click the second row, found through the hit map rather than by
    // guessing a coordinate.
    let r = d.hits().rect_of(Hit::Row(1)).expect("the second row is on screen");
    let pos = Point::new(r.center_x(), r.center_y());
    for _ in 0..2 {
        d.input(&InputEvent::PointerDown { pos, button: PointerButton::Primary, mods: Mods::NONE });
        d.input(&InputEvent::PointerUp { pos, button: PointerButton::Primary });
    }
    d.pump();
    assert_eq!(d.app().dir(), Path::new("/w/src"));
    assert_eq!(names(&d), vec!["main.rs"]);
}

#[test]
fn an_effect_goes_to_the_first_backend_that_claims_it() {
    let fs = Arc::new(sample_fs());
    let seen = Rc::new(RefCell::new(Vec::new()));
    let recorder = Recorder { seen: Rc::clone(&seen), done: VecDeque::new() };
    let mut d = Driver::new(config("/w"), vec![Inline::boxed(&fs), Box::new(recorder)]);
    d.pump();
    lay_out(&mut d);

    d.input(&InputEvent::Key { key: Key::End, mods: Mods::NONE, repeat: false });
    d.run(Command::Open);
    assert_eq!(
        *seen.borrow(),
        vec![Effect::Shell { verb: ShellVerb::Open, path: PathBuf::from("/w/notes.md") }],
        "the listing backend passed it on, and the next one took it"
    );
    d.pump();
    assert!(status_text(&d).contains("no application is associated"), "{}", status_text(&d));

    // A paste round trip: the key asks, the backend answers, the field gets it.
    d.run(Command::Filter);
    d.input(&InputEvent::Key { key: Key::Char('V'), mods: Mods::CTRL, repeat: false });
    d.pump();
    assert!(matches!(d.app().mode(), Mode::Filter(f) if f.text() == "from the clipboard"));
}

#[test]
fn an_effect_nobody_claims_is_answered_with_a_typed_failure() {
    // No backends at all: every effect is refused, and each refusal is specific.
    let mut d = Driver::new(config("/w"), Vec::new());
    match d.app().load() {
        Load::Failed { error: ScanError::Io { kind, path, .. }, .. } => {
            assert_eq!(*kind, io::ErrorKind::Unsupported);
            assert_eq!(path, &PathBuf::from("/w"));
        }
        other => panic!("expected a failed load, got {other:?}"),
    }

    d.run(Command::CopyPath);
    assert_eq!(status_text(&d), format!("Copy failed: {}", ClipboardError::NotAttached));
    assert_eq!(d.app().status().map(|s| s.level), Some(Level::Error));

    d.run(Command::Reveal);
    assert!(status_text(&d).contains(&ShellError::NotAttached.to_string()), "{}", status_text(&d));

    d.run(Command::EditPath);
    d.input(&InputEvent::Key { key: Key::Char('V'), mods: Mods::CTRL, repeat: false });
    assert_eq!(status_text(&d), format!("Paste failed: {}", ClipboardError::NotAttached));

    assert_eq!(d.pump(), Pumped { events: 0, more: false }, "nothing was left dangling");
    let errors = d.app().log().iter().filter(|r| r.kind == "error").count();
    assert!(errors >= 2, "the failures are in the event log too");
}

#[test]
fn quitting_is_the_one_effect_the_driver_keeps() {
    let fs = Arc::new(sample_fs());
    let mut d = Driver::new(config("/w"), vec![Inline::boxed(&fs)]);
    d.pump();
    assert!(!d.quit_requested());
    d.input(&InputEvent::Key { key: Key::Char('Q'), mods: Mods::CTRL, repeat: false });
    assert!(d.quit_requested());
}

/// A backend that always has something to say.
struct Chatterbox;

impl Backend for Chatterbox {
    fn name(&self) -> &'static str {
        "chatterbox"
    }

    fn submit(&mut self, effect: Effect) -> Option<Effect> {
        Some(effect)
    }

    fn poll(&mut self) -> Option<Event> {
        Some(Event::Backend { label: "still here".to_string() })
    }
}

#[test]
fn a_backend_that_never_runs_dry_costs_a_bounded_amount_per_frame() {
    let mut d = Driver::new(config("/w"), vec![Box::new(Chatterbox)]);
    let pumped = d.pump();
    assert_eq!(pumped, Pumped { events: MAX_EVENTS_PER_PUMP, more: true });
}

/// Holds a queue of labelled events and hands them out one per poll.
struct Scripted {
    queued: VecDeque<Event>,
}

impl Scripted {
    fn boxed(labels: &[&str]) -> Box<dyn Backend> {
        let queued = labels.iter().map(|l| Event::Backend { label: (*l).to_string() }).collect();
        Box::new(Scripted { queued })
    }
}

impl Backend for Scripted {
    fn name(&self) -> &'static str {
        "scripted"
    }

    fn submit(&mut self, effect: Effect) -> Option<Effect> {
        Some(effect)
    }

    fn poll(&mut self) -> Option<Event> {
        self.queued.pop_front()
    }
}

#[test]
fn a_backend_with_a_long_queue_does_not_starve_the_others() {
    let mut d = Driver::new(
        config("/w"),
        vec![Scripted::boxed(&["a1", "a2", "a3", "a4"]), Scripted::boxed(&["b1", "b2"])],
    );
    assert_eq!(d.pump(), Pumped { events: 6, more: false });
    let order: Vec<&str> =
        d.app().log().iter().filter(|r| r.kind == "backend").map(|r| r.detail.as_str()).collect();
    assert_eq!(order, vec!["a1", "b1", "a2", "b2", "a3", "a4"], "one from each per pass");
}

#[test]
fn the_pointer_shape_follows_what_is_under_it() {
    let fs = Arc::new(sample_fs());
    let mut d = Driver::new(config("/w"), vec![Inline::boxed(&fs)]);
    d.pump();
    lay_out(&mut d);
    assert_eq!(d.cursor(), Cursor::Arrow, "no pointer yet");

    let bar = d.hits().rect_of(Hit::PathBar).expect("the address bar is on screen");
    // The right-hand end is the empty part; the left holds the breadcrumbs.
    d.input(&InputEvent::PointerMove { pos: Point::new(bar.right() - 4.0, bar.center_y()) });
    assert_eq!(d.cursor(), Cursor::Text);

    let row = d.hits().rect_of(Hit::Row(0)).expect("a row is on screen");
    d.input(&InputEvent::PointerMove { pos: Point::new(row.center_x(), row.center_y()) });
    assert_eq!(d.cursor(), Cursor::Arrow);

    d.input(&InputEvent::PointerLeave);
    assert_eq!(d.cursor(), Cursor::Arrow);
}

#[test]
fn during_a_drag_the_pointer_says_whether_it_can_be_let_go_of_here() {
    // /w shows Docs, src, a2.rs, a10.rs, b.txt, notes.md.
    let fs = Arc::new(sample_fs());
    let mut d = Driver::new(config("/w"), vec![Inline::boxed(&fs)]);
    d.pump();
    lay_out(&mut d);
    let centre = |d: &Driver, hit: Hit| {
        let r = d.hits().rect_of(hit).expect("on screen");
        Point::new(r.center_x(), r.center_y())
    };
    let file = centre(&d, Hit::Row(4));
    d.input(&InputEvent::PointerMove { pos: file });
    d.input(&InputEvent::PointerDown { pos: file, button: PointerButton::Primary, mods: Mods::NONE });
    assert_eq!(d.cursor(), Cursor::Arrow, "a press is not yet a drag");

    let folder = centre(&d, Hit::Row(0));
    d.input(&InputEvent::PointerMove { pos: folder });
    assert!(matches!(d.app().mode(), Mode::Drag(_)));
    assert_eq!(d.cursor(), Cursor::Arrow, "over a folder that would take it");
    d.input(&InputEvent::PointerMove { pos: centre(&d, Hit::Row(3)) });
    assert_eq!(d.cursor(), Cursor::NoDrop, "over a file");
    // Over the address bar it is not an I-beam: nothing is about to be typed.
    let bar = d.hits().rect_of(Hit::PathBar).expect("the address bar is on screen");
    d.input(&InputEvent::PointerMove { pos: Point::new(bar.right() - 4.0, bar.center_y()) });
    assert_eq!(d.cursor(), Cursor::NoDrop);
    d.input(&InputEvent::PointerLeave);
    assert_eq!(d.cursor(), Cursor::NoDrop, "and outside the window there is nowhere to put it");

    d.input(&InputEvent::Key { key: Key::Escape, mods: Mods::NONE, repeat: false });
    d.input(&InputEvent::PointerMove { pos: file });
    assert_eq!(d.cursor(), Cursor::Arrow);
}

#[test]
fn pasted_text_lands_in_the_field_that_has_the_keyboard() {
    let fs = Arc::new(sample_fs());
    let mut d = Driver::new(config("/w"), vec![Inline::boxed(&fs)]);
    d.pump();

    // In the list a paste means nothing yet, and so does nothing.
    d.input(&InputEvent::Paste("stray".to_string()));
    assert!(matches!(d.app().mode(), Mode::Browse));
    assert_eq!(names(&d).len(), 6);

    // In the filter it is typed text, control characters removed, and it filters.
    d.run(Command::Filter);
    d.input(&InputEvent::Paste("a1\r\n".to_string()));
    d.pump();
    assert!(matches!(d.app().mode(), Mode::Filter(f) if f.text() == "a1"));
    assert_eq!(names(&d), vec!["a10.rs"]);

    // In the address bar it replaces the selected path.
    d.input(&InputEvent::Key { key: Key::Escape, mods: Mods::NONE, repeat: false });
    d.run(Command::EditPath);
    d.input(&InputEvent::Paste("/w/Docs".to_string()));
    d.input(&InputEvent::Key { key: Key::Enter, mods: Mods::NONE, repeat: false });
    d.pump();
    assert_eq!(d.app().dir(), Path::new("/w/Docs"));
}
