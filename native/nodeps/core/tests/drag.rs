//! Dragging rows with the mouse, from the press that begins it to what
//! letting go asks for.
//!
//! The first person to use Sift expected this and a right-click menu before
//! anything else. Like the menu it adds no operation: letting go over a
//! folder asks for the move or the copy that cut and paste already ask for.
//! What is new, and tested here, is everything before that: when a press is
//! still a click, what is carried, where it may be put down and where not,
//! and that nothing is moved by a drag that was given up.

mod support;

use sift_core::command::Command;
use sift_core::entry::Entry;
use sift_core::geom::Point;
use sift_core::input::{InputEvent, Key, Mods, PointerButton};
use sift_core::layout::{build, Frame};
use sift_core::ops::{Outcome, Request, TransferKind};
use sift_core::ports::{ClipboardFiles, ScanError};
use sift_core::scene::{DrawCmd, FixedMeasure, Hit};
use sift_core::state::{
    ActivityKind, Config, Effect, Event, Level, Load, Mode, Place, DRAG_MIN_MS, DRAG_SCROLL_ZONE, DRAG_SLOP,
};
use sift_core::theme::Theme;
use sift_core::view::SortKey;
use std::path::PathBuf;
use support::{sample_fs, FakeFs, Harness, T0};

/// `/w` shows, in order: Docs, src, a2.rs, a10.rs, b.txt, notes.md. The
/// sidebar has Workspace (`/w`) and Docs (`/w/Docs`).
fn at_w() -> Harness {
    Harness::start(sample_fs(), "/w")
}

const DOCS: Hit = Hit::Row(0);
const SRC: Hit = Hit::Row(1);
const A2: Hit = Hit::Row(2);
const A10: Hit = Hit::Row(3);
const B_TXT: Hit = Hit::Row(4);

fn p(s: &str) -> PathBuf {
    PathBuf::from(s)
}

fn v(names: &[&str]) -> Vec<String> {
    names.iter().map(|s| s.to_string()).collect()
}

fn centre(h: &Harness, hit: Hit) -> Point {
    let r = h.hits.rect_of(hit).unwrap_or_else(|| panic!("{hit:?} is not on screen"));
    Point::new(r.center_x(), r.center_y())
}

/// The pointer arrives at `pos` and the primary button goes down. Time
/// passes before anything else happens, as it does under a hand: what
/// follows is then long enough after the press to be a drag.
fn down_at(h: &mut Harness, pos: Point, mods: Mods) {
    press_at(h, pos, mods);
    h.tick(DRAG_MIN_MS + 250);
}

/// The same, with no time passing.
fn press_at(h: &mut Harness, pos: Point, mods: Mods) {
    h.accept_input(InputEvent::PointerMove { pos });
    h.accept_input(InputEvent::PointerDown { pos, button: PointerButton::Primary, mods });
    h.frame();
}

fn down(h: &mut Harness, hit: Hit) {
    let pos = centre(h, hit);
    down_at(h, pos, Mods::NONE);
}

fn move_to(h: &mut Harness, pos: Point) {
    h.accept_input(InputEvent::PointerMove { pos });
    h.frame();
}

fn up_at(h: &mut Harness, pos: Point) {
    h.accept_input(InputEvent::PointerUp { pos, button: PointerButton::Primary });
    h.pump();
}

/// Press on `from`, and carry it to the middle of `to`, button still down.
fn drag(h: &mut Harness, from: Hit, to: Hit) -> Point {
    down(h, from);
    let pos = centre(h, to);
    move_to(h, pos);
    pos
}

/// Press on `from`, carry it to `to`, and let go there.
fn drag_and_drop(h: &mut Harness, from: Hit, to: Hit) {
    let pos = drag(h, from, to);
    up_at(h, pos);
}

fn dragging(h: &Harness) -> bool {
    matches!(h.app.mode(), Mode::Drag(_))
}

/// What is being carried, as paths.
fn carried(h: &Harness) -> Vec<PathBuf> {
    match h.app.mode() {
        Mode::Drag(drag) => drag.sources.clone(),
        other => panic!("nothing is being dragged: {other:?}"),
    }
}

/// What the label at the pointer says.
fn label(h: &Harness) -> String {
    let hit = h.app.pointer().and_then(|pos| h.hits.at(pos));
    h.app.drag_label(h.app.drop_target(hit).as_ref()).expect("something is being dragged")
}

/// Everything the application has asked the outside for since last time.
fn asked(h: &mut Harness) -> Vec<Effect> {
    std::mem::take(&mut h.outbox)
}

/// The one transfer just asked for.
fn the_transfer(h: &mut Harness) -> (u64, TransferKind, Vec<PathBuf>, PathBuf) {
    match asked(h).as_slice() {
        [Effect::FileOp { id, request: Request::Transfer { kind, sources, dest } }] => {
            (*id, *kind, sources.clone(), dest.clone())
        }
        other => panic!("expected one transfer, got {other:?}"),
    }
}

fn done(created: &[&str]) -> Outcome {
    Outcome { created: created.iter().map(|s| p(s)).collect(), ..Outcome::default() }
}

fn status(h: &Harness) -> (Level, String) {
    let s = h.app.status().expect("a status message");
    (s.level, s.text.clone())
}

/// A folder of two hundred folders, `d000` to `d199`: more than a window shows.
fn long() -> Harness {
    let fs = FakeFs::default();
    fs.dir("/long", (0..200).map(|i| Entry::dir(&format!("d{i:03}"), Some(T0))).collect());
    Harness::start(fs, "/long")
}

// ---- when a press is a click, and when it is a drag -----------------------------

#[test]
fn a_press_that_does_not_move_is_still_a_click() {
    let mut h = at_w();
    let pos = centre(&h, B_TXT);
    down_at(&mut h, pos, Mods::NONE);
    // A hand is not still: this far is not a drag.
    move_to(&mut h, Point::new(pos.x + DRAG_SLOP, pos.y - DRAG_SLOP));
    assert!(!dragging(&h));
    up_at(&mut h, pos);
    assert_eq!(h.selected(), v(&["b.txt"]));
    assert_eq!(h.app.mode(), &Mode::Browse);
    assert!(asked(&mut h).is_empty());
}

#[test]
fn moving_further_than_a_hand_shakes_with_the_button_down_begins_a_drag() {
    let mut h = at_w();
    let pos = centre(&h, B_TXT);
    down_at(&mut h, pos, Mods::NONE);
    move_to(&mut h, Point::new(pos.x, pos.y + DRAG_SLOP + 1.0));
    assert!(dragging(&h));
    assert_eq!(carried(&h), vec![p("/w/b.txt")]);
    assert_eq!(h.selected(), v(&["b.txt"]), "what is pressed is what is selected, and that is what is carried");
    assert!(h.app.snapshot().contains("mode: drag \"b.txt\" (1 dragged)\n"), "{}", h.app.snapshot());
    assert!(asked(&mut h).is_empty(), "beginning a drag asks the outside for nothing");
}

#[test]
fn a_press_on_one_of_several_selected_rows_keeps_them_until_the_button_comes_up() {
    // In Explorer a click on one of several selected files selects it alone,
    // and a drag from it carries them all. Both begin with the same press, so
    // the others can only go once the button has come up without moving.
    let mut h = at_w();
    h.click(A2);
    h.click_with(B_TXT, Mods::SHIFT);
    assert_eq!(h.selected(), v(&["a2.rs", "a10.rs", "b.txt"]));

    let pos = centre(&h, A10);
    down_at(&mut h, pos, Mods::NONE);
    assert_eq!(h.selected(), v(&["a2.rs", "a10.rs", "b.txt"]), "all three are still selected under the button");
    assert_eq!(h.lead().as_deref(), Some("a10.rs"), "and the one pressed is the one the keyboard is on");
    up_at(&mut h, pos);
    assert_eq!(h.selected(), v(&["a10.rs"]), "let go of without moving, it was a click");
}

#[test]
fn everything_selected_is_carried_when_one_of_them_is_dragged() {
    let mut h = at_w();
    h.click(A2);
    h.click_with(B_TXT, Mods::SHIFT);
    drag(&mut h, A10, DOCS);
    assert_eq!(carried(&h), vec![p("/w/a2.rs"), p("/w/a10.rs"), p("/w/b.txt")]);
    assert_eq!(label(&h), "Move 3 items to Docs");
    let pos = centre(&h, DOCS);
    up_at(&mut h, pos);
    let (_, kind, sources, dest) = the_transfer(&mut h);
    assert_eq!((kind, dest), (TransferKind::Move, p("/w/Docs")));
    assert_eq!(sources, vec![p("/w/a2.rs"), p("/w/a10.rs"), p("/w/b.txt")]);
    assert_eq!(h.selected(), v(&["a2.rs", "a10.rs", "b.txt"]), "a drag is not a click: nothing was unselected");
}

#[test]
fn ctrl_on_a_selected_row_takes_it_out_when_the_button_comes_up_and_not_before() {
    let mut h = at_w();
    h.click(A2);
    h.click_with(B_TXT, Mods::SHIFT);
    let pos = centre(&h, A10);
    down_at(&mut h, pos, Mods::CTRL);
    assert_eq!(h.selected().len(), 3, "still selected while the button is down, so that it can be dragged");
    up_at(&mut h, pos);
    assert_eq!(h.selected(), v(&["a2.rs", "b.txt"]));

    // Ctrl on a row that is not selected adds it at once, as it always did.
    h.click_with(A10, Mods::CTRL);
    assert_eq!(h.selected(), v(&["a2.rs", "a10.rs", "b.txt"]));

    // Held and moved, Ctrl on a selected row is a drag of all of them, and
    // with Ctrl it is a copy.
    down_at(&mut h, pos, Mods::CTRL);
    let over = centre(&h, DOCS);
    move_to(&mut h, over);
    assert_eq!(carried(&h).len(), 3);
    assert_eq!(label(&h), "Copy 3 items to Docs");
}

#[test]
fn a_row_taken_out_of_the_selection_with_ctrl_is_not_dragged() {
    let mut h = at_w();
    h.click(A2);
    let pos = centre(&h, A2);
    // The click above left the button up. Ctrl on the only selected row:
    // it stays until the button comes up, and a move before that drags it.
    down_at(&mut h, pos, Mods::CTRL);
    up_at(&mut h, pos);
    assert!(h.selected().is_empty());
    move_to(&mut h, Point::new(pos.x, pos.y + 40.0));
    assert!(!dragging(&h), "the button is up: moving the pointer is only moving the pointer");
}

#[test]
fn opening_a_folder_with_two_clicks_does_not_leave_a_drag_behind() {
    let mut h = at_w();
    let pos = centre(&h, DOCS);
    h.click_at(pos, Mods::NONE);
    // The second press opens it. The button is still down when the pointer
    // moves on, and that is not a drag of whatever is now under it.
    h.accept_input(InputEvent::PointerDown { pos, button: PointerButton::Primary, mods: Mods::NONE });
    h.pump();
    assert!(h.at("/w/Docs"));
    move_to(&mut h, Point::new(pos.x, pos.y + 60.0));
    assert!(!dragging(&h));
    up_at(&mut h, Point::new(pos.x, pos.y + 60.0));
    assert!(asked(&mut h).is_empty());
}

#[test]
fn a_press_straight_after_a_drag_is_not_the_second_click_of_two() {
    // Two presses on a row, close together, open it. The first of these two
    // became a drag, so it was never a click.
    let mut h = at_w();
    let pos = centre(&h, DOCS);
    down_at(&mut h, pos, Mods::NONE);
    move_to(&mut h, Point::new(pos.x + 30.0, pos.y + 90.0));
    assert!(dragging(&h));
    up_at(&mut h, Point::new(pos.x + 30.0, pos.y + 90.0));
    h.click_at(pos, Mods::NONE);
    assert!(h.at("/w"), "the folder was pressed once, not opened");
    assert!(asked(&mut h).is_empty());
}

// ---- letting go ------------------------------------------------------------------

#[test]
fn a_file_let_go_of_over_a_folder_is_moved_into_it() {
    let mut h = at_w();
    let scans = h.fs.scan_count();
    drag(&mut h, B_TXT, DOCS);
    assert_eq!(label(&h), "Move b.txt to Docs");
    let pos = centre(&h, DOCS);
    up_at(&mut h, pos);

    assert_eq!(h.app.mode(), &Mode::Browse);
    let (id, kind, sources, dest) = the_transfer(&mut h);
    assert_eq!((kind, sources, dest), (TransferKind::Move, vec![p("/w/b.txt")], p("/w/Docs")));
    let activity = h.app.activity().expect("the move is running");
    assert_eq!((activity.kind, activity.text.as_str()), (ActivityKind::Move, "Moving b.txt to Docs\u{2026}"));
    assert_eq!(h.fs.scan_count(), scans, "nothing is read again until the move has ended");

    h.deliver(Event::OpDone { id, outcome: done(&["/w/Docs/b.txt"]) });
    h.pump();
    // What was dropped has left the screen. The message is what says where to.
    assert_eq!(status(&h), (Level::Info, "Moved b.txt to Docs".to_string()));
    assert_eq!(h.fs.scan_count(), scans + 1, "and the folder on screen is read again, since it has lost a file");
    assert!(h.app.activity().is_none());
}

#[test]
fn a_place_in_the_sidebar_takes_what_is_let_go_of_over_it() {
    let mut h = at_w();
    drag_and_drop(&mut h, B_TXT, Hit::Place(1));
    let (_, kind, sources, dest) = the_transfer(&mut h);
    assert_eq!((kind, sources, dest), (TransferKind::Move, vec![p("/w/b.txt")], p("/w/Docs")));
}

#[test]
fn a_step_of_the_address_bar_takes_what_is_let_go_of_over_it() {
    // In /w/Docs the address bar reads / > w > Docs.
    let mut h = Harness::start(sample_fs(), "/w/Docs");
    assert_eq!(h.names(), v(&["empty", "guide.md", "spec.pdf"]));
    drag(&mut h, Hit::Row(1), Hit::Crumb(1));
    assert_eq!(label(&h), "Move guide.md to w");
    let pos = centre(&h, Hit::Crumb(1));
    up_at(&mut h, pos);
    let (id, kind, sources, dest) = the_transfer(&mut h);
    assert_eq!((kind, sources, dest), (TransferKind::Move, vec![p("/w/Docs/guide.md")], p("/w")));
    h.deliver(Event::OpDone { id, outcome: done(&["/w/guide.md"]) });
    h.pump();
    assert_eq!(status(&h).1, "Moved guide.md to w");
}

#[test]
fn ctrl_makes_it_a_copy_and_shift_a_move_whenever_they_are_pressed() {
    let mut h = at_w();
    drag(&mut h, B_TXT, DOCS);
    assert_eq!(label(&h), "Move b.txt to Docs");
    // Pressed after the drag began: what counts is what is held when it ends.
    h.accept_input(InputEvent::Mods(Mods::CTRL));
    assert_eq!(label(&h), "Copy b.txt to Docs");
    h.accept_input(InputEvent::Mods(Mods::SHIFT));
    assert_eq!(label(&h), "Move b.txt to Docs");
    h.accept_input(InputEvent::Mods(Mods::CTRL));
    let pos = centre(&h, DOCS);
    up_at(&mut h, pos);
    let (id, kind, sources, dest) = the_transfer(&mut h);
    assert_eq!((kind, sources, dest), (TransferKind::Copy, vec![p("/w/b.txt")], p("/w/Docs")));
    assert_eq!(h.app.activity().map(|a| a.text.clone()).as_deref(), Some("Copying b.txt to Docs\u{2026}"));
    h.deliver(Event::OpDone { id, outcome: done(&["/w/Docs/b.txt"]) });
    h.pump();
    assert_eq!(status(&h).1, "Copied b.txt to Docs");

    // Let go of, Ctrl is no longer held: the next drag is a move again.
    h.accept_input(InputEvent::Mods(Mods::NONE));
    drag(&mut h, B_TXT, DOCS);
    assert_eq!(label(&h), "Move b.txt to Docs");
}

/// On Windows a drag onto another drive copies unless Shift is held, as in
/// Explorer. Which drive a path is on is read from how it is written, and
/// only Windows writes drives.
#[cfg(windows)]
#[test]
fn onto_another_drive_it_is_a_copy_unless_shift_is_held() {
    let fs = FakeFs::default();
    fs.dir(r"C:\w", vec![Entry::file("b.txt", Some(1), None), Entry::dir("Docs", None)]);
    let places = vec![
        Place { label: "Other".into(), path: PathBuf::from(r"D:\") },
        Place { label: "Same".into(), path: PathBuf::from(r"C:\elsewhere") },
    ];
    let cfg = Config {
        start: PathBuf::from(r"C:\w"),
        places,
        meta: Default::default(),
        now_ms: T0,
        size: (1180.0, 720.0),
    };
    let mut h = Harness::start_from(fs, cfg);
    assert_eq!(h.names(), v(&["Docs", "b.txt"]));
    drag(&mut h, Hit::Row(1), Hit::Place(0));
    assert_eq!(label(&h), "Copy b.txt to Other");
    h.accept_input(InputEvent::Mods(Mods::SHIFT));
    assert_eq!(label(&h), "Move b.txt to Other");
    h.accept_input(InputEvent::Mods(Mods::NONE));
    let pos = centre(&h, Hit::Place(1));
    move_to(&mut h, pos);
    assert_eq!(label(&h), "Move b.txt to Same", "within the drive it is a move");
    let pos = centre(&h, Hit::Place(0));
    move_to(&mut h, pos);
    up_at(&mut h, pos);
    let (_, kind, sources, dest) = the_transfer(&mut h);
    assert_eq!((kind, sources, dest), (TransferKind::Copy, vec![p(r"C:\w\b.txt")], p(r"D:\")));
}

// ---- where it cannot be put down -------------------------------------------------

#[test]
fn let_go_of_anywhere_that_is_not_a_folder_nothing_happens() {
    // A file, the empty part of the list, a column header, a button, and
    // somewhere outside the window altogether.
    let spots: [fn(&Harness) -> Point; 5] = [
        |h| centre(h, A10),
        |h| {
            let rows = h.app.metrics().rows;
            Point::new(rows.center_x(), rows.bottom() - 60.0)
        },
        |h| centre(h, Hit::Header(SortKey::Size)),
        |h| centre(h, Hit::Button(Command::Refresh)),
        |_| Point::new(-40.0, -40.0),
    ];
    for (k, spot) in spots.iter().enumerate() {
        let mut h = at_w();
        down(&mut h, B_TXT);
        let pos = spot(&h);
        move_to(&mut h, pos);
        assert!(dragging(&h), "spot {k}");
        assert_eq!(label(&h), "b.txt", "spot {k}: over nowhere it can go the label says only what is carried");
        up_at(&mut h, pos);
        assert_eq!(h.app.mode(), &Mode::Browse, "spot {k}");
        assert!(asked(&mut h).is_empty(), "spot {k}: nothing is asked for");
        assert_eq!(h.selected(), v(&["b.txt"]), "spot {k}: and nothing else has changed");
        assert!(h.at("/w"), "spot {k}: a button it was let go of over was not pressed");
        assert!(h.app.status().is_none(), "spot {k}");
    }
}

#[test]
fn the_folder_things_are_already_in_is_not_somewhere_to_put_them() {
    // Workspace is /w, and so is the last step of the address bar. A move to
    // where a thing already is would be nothing, and a copy would be a second
    // one beside it that nobody asked for.
    for target in [Hit::Place(0), Hit::Crumb(1)] {
        let mut h = at_w();
        drag(&mut h, B_TXT, target);
        assert_eq!(label(&h), "b.txt", "{target:?}");
        // Not with Ctrl held either.
        h.accept_input(InputEvent::Mods(Mods::CTRL));
        assert_eq!(label(&h), "b.txt", "{target:?}");
        let pos = centre(&h, target);
        up_at(&mut h, pos);
        assert!(asked(&mut h).is_empty(), "{target:?}");
        assert!(h.at("/w"), "{target:?}: and letting go there is not a click on it");
    }
}

#[test]
fn a_folder_is_not_put_into_itself_or_into_anything_inside_it() {
    let places = vec![
        Place { label: "Docs".into(), path: PathBuf::from("/w/Docs") },
        Place { label: "Inside".into(), path: PathBuf::from("/w/Docs/empty") },
        Place { label: "Beside".into(), path: PathBuf::from("/w/Docs2") },
    ];
    let cfg =
        Config { start: PathBuf::from("/w"), places, meta: Default::default(), now_ms: T0, size: (1180.0, 720.0) };
    // Its own row, itself in the sidebar, and a folder inside it. With Ctrl,
    // so that it is a copy: Docs is in the sidebar, and a folder that is does
    // not move at all (see below). A copy of a folder inside itself would
    // have no end.
    for target in [DOCS, Hit::Place(0), Hit::Place(1)] {
        let mut h = Harness::start_from(sample_fs(), cfg.clone());
        down(&mut h, DOCS);
        h.accept_input(InputEvent::Mods(Mods::CTRL));
        let pos = centre(&h, target);
        // Its own row is where the press was: go away and come back.
        move_to(&mut h, Point::new(pos.x + 30.0, pos.y + 90.0));
        move_to(&mut h, pos);
        assert!(dragging(&h), "{target:?}");
        assert_eq!(label(&h), "Docs", "{target:?}");
        up_at(&mut h, pos);
        assert!(asked(&mut h).is_empty(), "{target:?}");
    }
    // The same for a move, of a folder that may be moved: not onto itself.
    let mut h = Harness::start_from(sample_fs(), cfg.clone());
    down(&mut h, SRC);
    let pos = centre(&h, SRC);
    move_to(&mut h, Point::new(pos.x + 30.0, pos.y + 90.0));
    move_to(&mut h, pos);
    assert_eq!(label(&h), "src");
    up_at(&mut h, pos);
    assert!(asked(&mut h).is_empty());

    // A folder whose name only begins the same way is another folder.
    let mut h = Harness::start_from(sample_fs(), cfg);
    drag(&mut h, SRC, Hit::Place(2));
    assert_eq!(label(&h), "Move src to Beside");
    // And one folder goes into another like anything else.
    let pos = centre(&h, DOCS);
    move_to(&mut h, pos);
    assert_eq!(label(&h), "Move src to Docs");
    up_at(&mut h, pos);
    let (_, _, sources, dest) = the_transfer(&mut h);
    assert_eq!((sources, dest), (vec![p("/w/src")], p("/w/Docs")));
}

#[test]
fn a_folder_that_is_being_carried_is_not_somewhere_to_put_the_rest() {
    let mut h = at_w();
    h.click(SRC);
    h.click_with(B_TXT, Mods::CTRL);
    // Later, so that this press is not the second click of two.
    h.tick(5_000);
    // src and b.txt are carried. src is under the pointer.
    down(&mut h, B_TXT);
    let pos = centre(&h, SRC);
    move_to(&mut h, pos);
    assert_eq!(carried(&h), vec![p("/w/src"), p("/w/b.txt")]);
    assert_eq!(label(&h), "2 items");
    up_at(&mut h, pos);
    assert!(asked(&mut h).is_empty());
}

// ---- folders that stay where they are --------------------------------------------

#[test]
fn a_folder_in_the_sidebar_is_copied_by_dragging_and_never_moved() {
    // Docs is one of the sidebar's places. On Windows those are Desktop,
    // Documents and the like, which Windows knows by where they are. Explorer
    // moves one by telling Windows where it went. Sift would only move the
    // folder. And a drag is the easiest way there is to move a folder without
    // meaning to.
    let mut h = at_w();
    drag(&mut h, DOCS, SRC);
    assert_eq!(label(&h), "Docs is not moved by dragging. Hold Ctrl to copy it.");
    let pos = centre(&h, SRC);
    // Not with Shift either, which asks for a move by name.
    h.accept_input(InputEvent::Mods(Mods::SHIFT));
    assert_eq!(label(&h), "Docs is not moved by dragging. Hold Ctrl to copy it.");
    h.accept_input(InputEvent::Mods(Mods::NONE));
    up_at(&mut h, pos);
    assert!(asked(&mut h).is_empty(), "nothing is asked for");
    // The label has gone with the drag. The status bar says it once more.
    assert_eq!(status(&h), (Level::Info, "Docs is not moved by dragging. Hold Ctrl to copy it.".to_string()));

    // A copy leaves it where it is, and that is still offered.
    h.tick(10_000);
    drag(&mut h, DOCS, SRC);
    h.accept_input(InputEvent::Mods(Mods::CTRL));
    assert_eq!(label(&h), "Copy Docs to src");
    up_at(&mut h, pos);
    let (_, kind, sources, dest) = the_transfer(&mut h);
    assert_eq!((kind, sources, dest), (TransferKind::Copy, vec![p("/w/Docs")], p("/w/src")));
}

#[test]
fn a_folder_the_window_layer_names_stays_put_and_so_does_one_that_holds_it() {
    // What Windows keeps track of is more than what the sidebar shows:
    // Pictures, Music, the folder that holds every user's own. The window
    // layer names them when it starts.
    let mut h = at_w();
    drag(&mut h, SRC, DOCS);
    assert_eq!(label(&h), "Move src to Docs", "until it is named, src is a folder like any other");
    h.press(Key::Escape);

    h.deliver(Event::KnownFolders { paths: vec![p("/w/src")] });
    h.tick(10_000);
    drag(&mut h, SRC, DOCS);
    assert_eq!(label(&h), "src is not moved by dragging. Hold Ctrl to copy it.");
    h.press(Key::Escape);

    // Among several things it is the one that is named, and none of them moves.
    h.click(SRC);
    h.click_with(B_TXT, Mods::CTRL);
    h.tick(10_000);
    drag(&mut h, B_TXT, DOCS);
    assert_eq!(carried(&h).len(), 2);
    assert_eq!(label(&h), "src is not moved by dragging. Hold Ctrl to copy it.");
    let pos = centre(&h, DOCS);
    up_at(&mut h, pos);
    assert!(asked(&mut h).is_empty());

    // What is inside one of them is an ordinary file.
    let mut h = Harness::start(sample_fs(), "/w/src");
    h.deliver(Event::KnownFolders { paths: vec![p("/w/src")] });
    drag(&mut h, Hit::Row(0), Hit::Crumb(1));
    assert_eq!(label(&h), "Move main.rs to w");

    // And a folder that holds one stays with it: moving / w would move Docs.
    let mut h = Harness::start(sample_fs(), "/");
    assert_eq!(h.names(), v(&["w"]));
    let pos = centre(&h, Hit::Row(0));
    down_at(&mut h, pos, Mods::NONE);
    move_to(&mut h, Point::new(pos.x, pos.y + 80.0));
    assert_eq!(label(&h), "w is not moved by dragging. Hold Ctrl to copy it.");
}

// ---- giving it up ----------------------------------------------------------------

#[test]
fn a_drag_let_go_of_as_soon_as_it_began_is_taken_for_a_slip() {
    // A hand that moves during a click can carry a file onto the next row.
    // If that row is a folder the file is gone from the list, into a place
    // nobody chose, and there is no undo. A drag takes longer than a click.
    let mut h = at_w();
    let from = centre(&h, B_TXT);
    let over = centre(&h, DOCS);
    press_at(&mut h, from, Mods::NONE);
    h.tick(DRAG_MIN_MS - 1);
    move_to(&mut h, over);
    assert!(dragging(&h));
    up_at(&mut h, over);
    assert!(asked(&mut h).is_empty(), "nothing is asked for");
    assert_eq!(status(&h), (Level::Info, "Too quick to be a drag: nothing was moved".to_string()));
    assert_eq!(h.selected(), v(&["b.txt"]));

    // Held a moment longer, the same movement is a drag.
    h.tick(10_000);
    press_at(&mut h, from, Mods::NONE);
    h.tick(DRAG_MIN_MS);
    move_to(&mut h, over);
    up_at(&mut h, over);
    let (_, kind, sources, dest) = the_transfer(&mut h);
    assert_eq!((kind, sources, dest), (TransferKind::Move, vec![p("/w/b.txt")], p("/w/Docs")));
}

#[test]
fn esc_lets_go_of_it_and_no_other_key_reaches_the_list() {
    let mut h = at_w();
    let pos = drag(&mut h, B_TXT, DOCS);
    // A Delete pressed during a drag must not be a delete of what is carried.
    h.press(Key::Delete);
    h.key(Mods::CTRL, Key::Char('A'));
    h.key(Mods::CTRL, Key::Char('X'));
    h.press(Key::Enter);
    h.press(Key::F(2));
    h.text("n");
    h.accept_input(InputEvent::Paste("text".to_string()));
    assert!(dragging(&h), "none of those ends it");
    assert!(asked(&mut h).is_empty(), "and none of them was acted on");
    assert_eq!(h.selected(), v(&["b.txt"]));
    assert!(h.at("/w"));

    h.press(Key::Escape);
    assert_eq!(h.app.mode(), &Mode::Browse);
    assert_eq!(h.selected(), v(&["b.txt"]), "what was carried is where it was, and still selected");
    // The button is still down. When it comes up over the folder, that is
    // not a drop: the drag was given up.
    up_at(&mut h, pos);
    assert!(asked(&mut h).is_empty());
}

#[test]
fn losing_the_window_lets_go_of_it_without_putting_it_down() {
    // The button's release goes to whichever window took the keyboard, so it
    // is never reported here. If it were made up, it would be made up over
    // whatever the pointer happened to be on, and that would be a move.
    let mut h = at_w();
    let pos = drag(&mut h, B_TXT, DOCS);
    h.accept_input(InputEvent::PointerCancel);
    h.pump();
    assert_eq!(h.app.mode(), &Mode::Browse);
    assert!(asked(&mut h).is_empty());
    up_at(&mut h, pos);
    assert!(asked(&mut h).is_empty());

    // The same before the pointer has moved: the press is forgotten.
    down(&mut h, A10);
    h.accept_input(InputEvent::PointerCancel);
    move_to(&mut h, pos);
    assert!(!dragging(&h));
}

#[test]
fn another_button_during_a_drag_lets_go_of_it_and_does_nothing_else() {
    let mut h = at_w();
    let pos = drag(&mut h, B_TXT, DOCS);
    h.accept_input(InputEvent::PointerDown { pos, button: PointerButton::Secondary, mods: Mods::NONE });
    h.pump();
    assert_eq!(h.app.mode(), &Mode::Browse, "no menu: the button ended a drag");
    assert_eq!(h.selected(), v(&["b.txt"]));
    up_at(&mut h, pos);
    assert!(asked(&mut h).is_empty());
}

#[test]
fn rows_that_change_under_a_drag_end_it() {
    // What is lit is a row by where it is. Sorted, the row there is another.
    let mut h = at_w();
    let pos = drag(&mut h, B_TXT, DOCS);
    h.run_command(Command::Sort(SortKey::Size));
    assert_eq!(h.app.mode(), &Mode::Browse);
    up_at(&mut h, pos);
    assert!(asked(&mut h).is_empty());

    // And so does a folder arriving.
    let mut h = at_w();
    let pos = drag(&mut h, B_TXT, DOCS);
    h.run_command(Command::Refresh);
    assert_eq!(h.app.mode(), &Mode::Browse);
    up_at(&mut h, pos);
    assert!(asked(&mut h).is_empty());

    // And a window of another size, where nothing is where it was.
    let mut h = at_w();
    let pos = drag(&mut h, B_TXT, DOCS);
    h.resize(900.0, 600.0);
    assert_eq!(h.app.mode(), &Mode::Browse);
    up_at(&mut h, pos);
    assert!(asked(&mut h).is_empty());
}

#[test]
fn while_an_operation_runs_a_drop_is_refused_and_says_why() {
    let mut h = at_w();
    h.key(Mods::CTRL, Key::Char('V'));
    assert_eq!(asked(&mut h), vec![Effect::ReadClipboardFiles]);
    h.deliver(Event::ClipboardFiles(Ok(ClipboardFiles { paths: vec![p("/x/big.bin")], cut: false })));
    let (running, ..) = the_transfer(&mut h);

    drag_and_drop(&mut h, B_TXT, DOCS);
    assert!(asked(&mut h).is_empty(), "one operation at a time");
    let (level, text) = status(&h);
    assert_eq!(level, Level::Warn);
    assert!(text.starts_with("Wait for the operation in progress"), "{text}");
    assert_eq!(h.app.activity().map(|a| a.id), Some(running), "and the one that was running still is");
}

// ---- a list longer than the window -----------------------------------------------

#[test]
fn held_at_the_bottom_of_a_long_list_a_drag_scrolls_it_to_folders_that_were_off_screen() {
    // The first folder anyone tried Sift on fills the window: most of its
    // folders are below the last row shown. Something being carried has to be
    // able to get to them.
    let mut h = long();
    let rows = h.app.metrics().rows;
    down(&mut h, Hit::Row(1));
    let middle = Point::new(rows.center_x(), rows.center_y());
    move_to(&mut h, middle);
    assert!(dragging(&h));
    assert_eq!(h.app.next_wake_ms(), None, "in the middle of the list nothing moves by itself");
    h.tick(16);
    assert_eq!(h.app.scroll(), 0.0);

    let edge = Point::new(rows.center_x(), rows.bottom() - DRAG_SCROLL_ZONE * 0.5);
    move_to(&mut h, edge);
    assert_eq!(h.app.next_wake_ms(), Some(16), "at the edge it asks for the next frame");
    for _ in 0..10 {
        h.tick(16);
    }
    let after_ten = h.app.scroll();
    assert!(after_ten > 0.0);
    for _ in 0..10 {
        h.tick(16);
    }
    assert!((h.app.scroll() - 2.0 * after_ten).abs() < 1e-6, "it scrolls by the time that has passed");

    // After a pause it goes on from where it was. It does not jump.
    let before = h.app.scroll();
    h.tick(60_000);
    let step = h.app.scroll() - before;
    h.tick(50);
    assert!((h.app.scroll() - before - 2.0 * step).abs() < 1e-6, "a minute counts for no more than a twentieth of a second");

    // What is under the pointer now was not on screen when the drag began.
    for _ in 0..40 {
        h.tick(50);
    }
    h.frame();
    let Some(Hit::Row(under)) = h.hits.at(edge) else { panic!("a row is under the pointer") };
    assert!(under > 30, "row {under}");
    assert_eq!(label(&h), format!("Move d001 to d{under:03}"));
    up_at(&mut h, edge);
    let (_, kind, sources, dest) = the_transfer(&mut h);
    assert_eq!((kind, sources, dest), (TransferKind::Move, vec![p("/long/d001")], p(&format!("/long/d{under:03}"))));
}

#[test]
fn the_scrolling_stops_at_either_end_and_away_from_the_edges() {
    let mut h = long();
    let m = h.app.metrics();
    let rows = m.rows;
    let max = m.max_scroll(200);
    down(&mut h, Hit::Row(1));
    let bottom = Point::new(rows.center_x(), rows.bottom() - 2.0);
    move_to(&mut h, bottom);
    for _ in 0..400 {
        h.tick(50);
    }
    assert_eq!(h.app.scroll(), max, "the end of the list is as far as it goes");
    assert_eq!(h.app.next_wake_ms(), None, "and once there it stops asking for frames");

    // Over the column headers it goes back up, all the way and no further.
    let header = Point::new(rows.center_x(), m.header.center_y());
    move_to(&mut h, header);
    assert_eq!(h.app.next_wake_ms(), Some(16));
    h.tick(16);
    assert!(h.app.scroll() < max);
    for _ in 0..400 {
        h.tick(50);
    }
    assert_eq!(h.app.scroll(), 0.0);
    assert_eq!(h.app.next_wake_ms(), None);

    // On the way to the sidebar, level with the last row, the list keeps still.
    h.wheel(-260.0);
    let scrolled = h.app.scroll();
    assert_eq!(scrolled, 260.0, "the wheel still turns the list under a drag");
    assert!(dragging(&h));
    move_to(&mut h, Point::new(rows.x - 40.0, rows.bottom() - 2.0));
    assert_eq!(h.app.next_wake_ms(), None);
    h.tick(50);
    assert_eq!(h.app.scroll(), scrolled);

    // And with the button up, the edge of the list is only the edge of the list.
    h.press(Key::Escape);
    move_to(&mut h, bottom);
    h.tick(50);
    assert_eq!(h.app.scroll(), scrolled);
}

// ---- what is drawn ---------------------------------------------------------------

#[test]
fn the_folder_that_would_take_it_is_lit_and_a_label_says_what_letting_go_would_do() {
    let theme = Theme::dark();
    let lit = |h: &Harness| -> Vec<sift_core::geom::Rect> {
        let mut measure = FixedMeasure;
        let (scene, _) = build(&h.app, &theme, &mut measure, &Frame::default());
        scene
            .cmds
            .iter()
            .filter_map(|cmd| match cmd {
                DrawCmd::Rect { rect, color, .. } if *color == theme.accent.alpha(48) => Some(*rect),
                _ => None,
            })
            .collect()
    };

    let mut h = at_w();
    assert!(lit(&h).is_empty());
    drag(&mut h, B_TXT, DOCS);
    let docs = h.hits.rect_of(DOCS).expect("the row is on screen");
    assert_eq!(lit(&h), vec![docs], "the folder under the pointer, and nothing else");
    let texts = h.frame();
    assert!(texts.iter().any(|t| t == "Move b.txt to Docs"), "{texts:?}");

    // Over a file nothing is lit, and the label is only what is carried.
    let pos = centre(&h, A10);
    move_to(&mut h, pos);
    assert!(lit(&h).is_empty());
    let texts = h.frame();
    assert!(texts.iter().any(|t| t == "b.txt") && !texts.iter().any(|t| t.starts_with("Move ")), "{texts:?}");

    // A place in the sidebar and a step of the address bar are lit the same way.
    for target in [Hit::Place(1), Hit::Crumb(0)] {
        let pos = centre(&h, target);
        move_to(&mut h, pos);
        assert_eq!(lit(&h), vec![h.hits.rect_of(target).expect("on screen")], "{target:?}");
    }

    // The label is not something to drop on, and takes no click: the hit map
    // of a frame with a drag in it is the hit map without one.
    let during = h.hits.len();
    h.press(Key::Escape);
    h.frame();
    assert_eq!(h.hits.len(), during);
    assert!(lit(&h).is_empty());
}

#[test]
fn the_label_stays_inside_the_window() {
    let mut h = Harness::start_with(sample_fs(), "/w", Default::default(), (420.0, 300.0));
    down(&mut h, B_TXT);
    for pos in [Point::new(417.0, 297.0), Point::new(2.0, 2.0), Point::new(417.0, 2.0), Point::new(2.0, 297.0)] {
        move_to(&mut h, pos);
        let mut measure = FixedMeasure;
        let (scene, _) = build(&h.app, &Theme::dark(), &mut measure, &Frame::default());
        let overlay = Theme::dark().overlay;
        let chip = scene
            .cmds
            .iter()
            .rev()
            .find_map(|cmd| match cmd {
                DrawCmd::Rect { rect, color, .. } if *color == overlay => Some(*rect),
                _ => None,
            })
            .expect("the label is drawn");
        assert!(chip.x >= 0.0 && chip.y >= 0.0 && chip.right() <= 420.0 && chip.bottom() <= 300.0, "{chip:?} at {pos:?}");
    }
}

// ---- files from another program --------------------------------------------------

#[test]
fn files_let_go_of_from_another_program_are_copied_into_the_folder_on_screen() {
    let mut h = at_w();
    h.accept_input(InputEvent::FilesHover { count: 2 });
    let texts = h.frame();
    assert!(texts.iter().any(|t| t == "Drop to copy 2 items into w"), "{texts:?}");

    h.accept_input(InputEvent::FilesDropped { paths: vec![p("/x/one.txt"), p("/x/two.txt")] });
    h.pump();
    assert_eq!(h.app.incoming(), 0, "they are no longer held over the window");
    let (id, kind, sources, dest) = the_transfer(&mut h);
    // A copy, always: the window answers "copy" to the program they come
    // from, which then leaves its own where they are.
    assert_eq!((kind, sources, dest), (TransferKind::Copy, vec![p("/x/one.txt"), p("/x/two.txt")], p("/w")));
    h.deliver(Event::OpDone { id, outcome: done(&["/w/one.txt", "/w/two.txt"]) });
    h.pump();
    assert_eq!(status(&h), (Level::Info, "Copied 2 items".to_string()));
}

#[test]
fn files_taken_away_again_without_being_let_go_of_leave_nothing_behind() {
    let mut h = at_w();
    h.accept_input(InputEvent::FilesHover { count: 1 });
    assert!(h.frame().iter().any(|t| t == "Drop to copy 1 item into w"));
    h.accept_input(InputEvent::FilesHover { count: 0 });
    assert!(!h.frame().iter().any(|t| t.starts_with("Drop to copy")));
    assert!(asked(&mut h).is_empty());
}

#[test]
fn what_is_already_in_this_folder_is_not_copied_beside_itself() {
    // Dragged out of Explorer showing this very folder and let go of here.
    let mut h = at_w();
    h.accept_input(InputEvent::FilesDropped { paths: vec![p("/w/b.txt")] });
    h.pump();
    assert!(asked(&mut h).is_empty());
    assert_eq!(status(&h), (Level::Info, "Already in this folder".to_string()));

    // Among others, it is the others that are copied.
    h.accept_input(InputEvent::FilesDropped { paths: vec![p("/w/b.txt"), p("/x/one.txt")] });
    h.pump();
    let (_, kind, sources, dest) = the_transfer(&mut h);
    assert_eq!((kind, sources, dest), (TransferKind::Copy, vec![p("/x/one.txt")], p("/w")));
}

#[test]
fn files_are_not_taken_while_an_operation_runs_or_into_a_folder_that_was_not_read() {
    let mut h = at_w();
    h.accept_input(InputEvent::FilesDropped { paths: vec![p("/x/one.txt")] });
    h.pump();
    let (running, ..) = the_transfer(&mut h);
    h.accept_input(InputEvent::FilesDropped { paths: vec![p("/x/two.txt")] });
    h.pump();
    assert!(asked(&mut h).is_empty());
    assert!(status(&h).1.starts_with("Wait for the operation in progress"));
    assert_eq!(h.app.activity().map(|a| a.id), Some(running));

    // A folder that could not be read is not one to write into.
    let fs = FakeFs::default();
    fs.broken("/locked", ScanError::AccessDenied { path: p("/locked") });
    let mut h = Harness::start(fs, "/locked");
    assert!(matches!(h.app.load(), Load::Failed { .. }));
    h.accept_input(InputEvent::FilesHover { count: 1 });
    assert!(h.frame().iter().any(|t| t == "Nothing can be dropped here: this folder has not been read"));
    h.accept_input(InputEvent::FilesDropped { paths: vec![p("/x/one.txt")] });
    h.pump();
    assert!(asked(&mut h).is_empty());
    assert_eq!(status(&h), (Level::Warn, "Nothing was copied: this folder has not been read".to_string()));
}
