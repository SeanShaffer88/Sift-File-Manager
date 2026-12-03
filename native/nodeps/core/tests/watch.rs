//! Live refresh: the folder on screen is watched, and a change made by
//! anything else is read in by itself.
//!
//! The watch is an effect and its answers are events, like everything else
//! that crosses the boundary. These tests record the effects and deliver
//! the events by hand, which is the whole of the seam: what the core asks
//! for, and what it does with what comes back.

mod support;

use sift_core::command::Command;
use sift_core::driver::{Backend, Driver};
use sift_core::effects::perform;
use sift_core::entry::Entry;
use sift_core::input::Key;
use sift_core::meta::Metadata;
use sift_core::ports::{Cancel, WatchError};
use sift_core::scene::Hit;
use sift_core::state::{Config, Effect, Event};
use std::cell::RefCell;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use support::{sample_fs, FakeFs, Harness, T0};

fn at_w() -> Harness {
    Harness::start(sample_fs(), "/w")
}

fn changed(dir: &str) -> Event {
    Event::FolderChanged { dir: PathBuf::from(dir), many: false }
}

/// /w with one file more and one file fewer than the sample tree.
fn changed_w(fs: &FakeFs) {
    fs.dir(
        "/w",
        vec![
            Entry::file("b.txt", Some(300), Some(T0 - 5_000)),
            Entry::dir("src", Some(T0 - 90_000)),
            Entry::file("a10.rs", Some(20), Some(T0 - 1_000)),
            Entry::dir("Docs", Some(T0 - 9_000_000)),
            Entry::dir(".git", None),
            Entry::file("notes.md", Some(2048), Some(T0 - 86_400_000)),
            Entry::file("c.txt", Some(7), Some(T0)),
        ],
    );
}

#[test]
fn the_folder_on_screen_is_the_one_asked_to_be_watched() {
    let mut h = at_w();
    assert_eq!(h.watches, vec![PathBuf::from("/w")], "the first listing asks for its folder");

    // A refresh of the folder already watched asks for nothing again.
    h.run_command(Command::Refresh);
    assert_eq!(h.watches, vec![PathBuf::from("/w")]);

    // Going somewhere else asks for that folder instead.
    h.click(Hit::Row(1));
    h.tick(200);
    h.click(Hit::Row(1));
    assert!(h.at("/w/src"));
    assert_eq!(h.watches, vec![PathBuf::from("/w"), PathBuf::from("/w/src")]);

    // And coming back asks for the first one again: the watch follows.
    h.run_command(Command::GoBack);
    assert!(h.at("/w"));
    assert_eq!(h.watches, vec![PathBuf::from("/w"), PathBuf::from("/w/src"), PathBuf::from("/w")]);
}

#[test]
fn a_change_reads_the_folder_again_and_keeps_the_selection_that_is_still_there() {
    let mut h = at_w();
    h.click(Hit::Row(4));
    assert_eq!(h.selected(), vec!["b.txt".to_string()]);

    changed_w(&h.fs);
    let scans = h.fs.scan_count();
    h.deliver(changed("/w"));
    h.pump();

    assert_eq!(h.fs.scan_count(), scans + 1, "one change, one reading");
    assert_eq!(h.names(), vec!["Docs", "src", "a10.rs", "b.txt", "c.txt", "notes.md"]);
    assert_eq!(h.selected(), vec!["b.txt".to_string()], "what was selected is selected still");
    assert_eq!(h.lead().as_deref(), Some("b.txt"));
}

#[test]
fn a_change_under_a_filter_keeps_the_filter() {
    let mut h = at_w();
    h.run_command(Command::Filter);
    h.text("a");
    h.press(Key::Enter);
    assert_eq!(h.names(), vec!["a2.rs", "a10.rs"]);

    changed_w(&h.fs);
    h.fs.dir(
        "/w",
        vec![
            Entry::file("b.txt", Some(300), Some(T0 - 5_000)),
            Entry::dir("src", Some(T0 - 90_000)),
            Entry::file("a10.rs", Some(20), Some(T0 - 1_000)),
            Entry::dir("Docs", Some(T0 - 9_000_000)),
            Entry::file("a2.rs", Some(4096), None),
            Entry::dir(".git", None),
            Entry::file("notes.md", Some(2048), Some(T0 - 86_400_000)),
            Entry::file("avocado.txt", Some(7), Some(T0)),
        ],
    );
    h.deliver(changed("/w"));
    h.pump();
    assert_eq!(h.names(), vec!["a2.rs", "a10.rs", "avocado.txt"], "the new match is in, the rest still filtered out");
}

#[test]
fn a_change_that_takes_the_selected_file_takes_the_selection_with_it() {
    let mut h = at_w();
    h.click(Hit::Row(2));
    assert_eq!(h.selected(), vec!["a2.rs".to_string()]);

    changed_w(&h.fs);
    h.deliver(changed("/w"));
    h.pump();

    assert!(!h.names().contains(&"a2.rs".to_string()));
    assert!(h.selected().is_empty(), "a selection of what is gone is no selection");
    assert_eq!(h.lead(), None);
}

#[test]
fn a_change_in_a_folder_that_is_not_on_screen_is_not_read() {
    let mut h = at_w();
    let scans = h.fs.scan_count();
    h.deliver(changed("/w/Docs"));
    h.pump();
    assert_eq!(h.fs.scan_count(), scans, "nothing was read again");
    assert_eq!(h.names(), vec!["Docs", "src", "a2.rs", "a10.rs", "b.txt", "notes.md"]);
    assert!(h.app.log().iter().any(|r| r.kind == "stale"), "and it is written down as stale");
}

#[test]
fn too_many_changes_is_a_full_reading_and_is_logged_as_one() {
    let mut h = at_w();
    changed_w(&h.fs);
    h.deliver(Event::FolderChanged { dir: PathBuf::from("/w"), many: true });
    h.pump();
    assert!(h.names().contains(&"c.txt".to_string()), "the folder was read again in full");
    assert!(
        h.app.log().iter().any(|r| r.kind == "changed" && r.detail.contains("too fast to follow")),
        "the log says why"
    );
}

#[test]
fn changes_that_arrive_while_a_reading_is_on_its_way_collapse_into_one_more() {
    let mut h = at_w();
    changed_w(&h.fs);
    let scans = h.fs.scan_count();

    h.deliver(changed("/w"));
    assert_eq!(h.queue.len(), 1, "the first change starts a reading");
    h.deliver(changed("/w"));
    h.deliver(changed("/w"));
    assert_eq!(h.queue.len(), 1, "the others start nothing: a reading is already on its way");

    h.pump();
    assert_eq!(h.fs.scan_count(), scans + 2, "the reading, and one more for what arrived during it");
    assert!(h.names().contains(&"c.txt".to_string()));
    assert!(h.queue.is_empty(), "and then it settles");
}

#[test]
fn a_change_waits_for_the_keyboard_like_a_list_left_out_of_date_by_an_operation() {
    let mut h = at_w();
    h.run_command(Command::Filter);
    changed_w(&h.fs);
    let scans = h.fs.scan_count();

    h.deliver(changed("/w"));
    assert!(h.queue.is_empty(), "while the filter has the keyboard the list is not read");
    assert_eq!(h.fs.scan_count(), scans);

    h.press(Key::Escape);
    h.pump();
    assert!(h.names().contains(&"c.txt".to_string()), "once it is given up, the reading happens");
}

#[test]
fn a_watch_that_failed_is_logged_not_shown_and_refreshing_by_hand_still_works() {
    let mut h = at_w();
    h.deliver(Event::WatchFailed { dir: PathBuf::from("/w"), error: WatchError::Unsupported });
    assert!(h.app.status().is_none(), "nothing is said in the window");
    assert!(
        h.app.log().iter().any(|r| r.kind == "watch" && r.detail.contains("only available on Windows")),
        "it is in the log instead"
    );

    changed_w(&h.fs);
    h.run_command(Command::Refresh);
    assert!(h.names().contains(&"c.txt".to_string()), "F5 is what it always was");
    assert_eq!(h.watches, vec![PathBuf::from("/w")], "and the failed watch is not asked for again");
}

/// Lists folders against the in-memory tree, inside `submit`, holding the
/// answer for `poll`: the shape of the real workers without the threads.
struct Loader {
    fs: Arc<FakeFs>,
    done: VecDeque<Event>,
}

/// A watcher that writes down what it was asked to watch and reports the
/// changes it is told to report.
struct FakeWatch {
    asked: Rc<RefCell<Vec<PathBuf>>>,
    news: Rc<RefCell<VecDeque<Event>>>,
}

impl Backend for Loader {
    fn name(&self) -> &'static str {
        "loader"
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

impl Backend for FakeWatch {
    fn name(&self) -> &'static str {
        "watcher"
    }

    fn submit(&mut self, effect: Effect) -> Option<Effect> {
        match effect {
            Effect::Watch { dir } => {
                self.asked.borrow_mut().push(dir);
                None
            }
            other => Some(other),
        }
    }

    fn poll(&mut self) -> Option<Event> {
        self.news.borrow_mut().pop_front()
    }
}

#[test]
fn through_the_driver_a_backend_is_asked_and_its_news_is_read_in() {
    let fs = Arc::new(sample_fs());
    let asked = Rc::new(RefCell::new(Vec::new()));
    let news = Rc::new(RefCell::new(VecDeque::new()));
    let mut d = Driver::new(
        Config {
            start: PathBuf::from("/w"),
            places: Vec::new(),
            meta: Metadata::default(),
            now_ms: T0,
            size: (1180.0, 720.0),
        },
        vec![
            Box::new(Loader { fs: Arc::clone(&fs), done: VecDeque::new() }),
            Box::new(FakeWatch { asked: Rc::clone(&asked), news: Rc::clone(&news) }),
        ],
    );
    d.pump();
    assert_eq!(*asked.borrow(), vec![PathBuf::from("/w")], "the backend was asked to watch the folder shown");
    assert_eq!(d.app().model().len(), 6);

    // The folder changes, the backend says so, and the listing follows.
    changed_w(&fs);
    news.borrow_mut().push_back(changed("/w"));
    d.pump();
    let m = d.app().model();
    let names: Vec<String> = (0..m.len()).filter_map(|i| m.row(i)).map(|r| r.name.clone()).collect();
    assert!(names.contains(&"c.txt".to_string()), "{names:?}");
    assert_eq!(*asked.borrow(), vec![PathBuf::from("/w")], "a change asks for no new watch");
    assert_eq!(Path::new("/w"), d.app().dir());
}
