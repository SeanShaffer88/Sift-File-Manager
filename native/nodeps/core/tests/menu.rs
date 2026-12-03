//! The right-click menu, from the click that opens it to what an entry does.
//!
//! The first person to use Sift expected this before anything else. Every
//! file operation was behind a key or the command palette, and a file manager
//! is used with the mouse. The menu adds no operation: each entry is a command
//! that was already there, run the way its key runs it. What is tested here is
//! the part that is new: what a right-click selects, what the menu offers and
//! where, that a key meant for the menu never reaches the list under it, and
//! that a menu about some rows never outlives them.

mod support;

use sift_core::command::Command;
use sift_core::entry::Entry;
use sift_core::geom::{Point, Rect};
use sift_core::input::{InputEvent, Key, Mods, PointerButton};
use sift_core::ops::Request;
use sift_core::ports::{ClipboardFiles, ShellVerb, Trashed};
use sift_core::scene::Hit;
use sift_core::state::{Effect, Event, Mode, NEW_FOLDER};
use sift_core::view::SortKey;
use std::path::PathBuf;
use support::{sample_fs, FakeFs, Harness};

/// What a row offers in `/w`. New folder and Paste are about the folder; the
/// last, as in Explorer, is about the row again.
const ROW_TITLES: [&str; 11] = [
    "Open",
    "Open with\u{2026}",
    "Show in Explorer",
    "Cut",
    "Copy",
    "Copy path",
    "Rename",
    "Delete to the Recycle Bin",
    "New folder",
    "Paste into w",
    "Properties",
];
const FOLDER_TITLES: [&str; 8] = [
    "New folder",
    "Paste",
    "Refresh",
    "Select all",
    "Show or hide hidden files",
    "Show in Explorer",
    "Copy path",
    "Properties",
];

/// The entry of a row's menu that pastes, which names the folder on screen.
fn paste_entry(h: &Harness) -> String {
    offered(h).into_iter().find(|t| t.starts_with("Paste into ")).expect("a row's menu can paste")
}

/// `/w` shows, in order: Docs, src, a2.rs, a10.rs, b.txt, notes.md.
fn at_w() -> Harness {
    Harness::start(sample_fs(), "/w")
}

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

/// A right-click: the pointer arrives, the button goes down and comes up.
fn right_click_at(h: &mut Harness, pos: Point) {
    h.accept_input(InputEvent::PointerMove { pos });
    h.button(PointerButton::Secondary, pos);
}

fn right_click(h: &mut Harness, hit: Hit) {
    let pos = centre(h, hit);
    right_click_at(h, pos);
}

/// A point in the list that has no row under it.
fn below_the_rows(h: &Harness) -> Point {
    let rows = h.app.metrics().rows;
    Point::new(rows.center_x(), rows.bottom() - 6.0)
}

/// What the open menu says, from the top, or nothing when none is open.
fn offered(h: &Harness) -> Vec<String> {
    match h.app.mode() {
        Mode::Menu(menu) => menu.items.iter().map(|item| item.label.clone()).collect(),
        _ => Vec::new(),
    }
}

fn is_open(h: &Harness) -> bool {
    matches!(h.app.mode(), Mode::Menu(_))
}

fn highlight(h: &Harness) -> Option<usize> {
    match h.app.mode() {
        Mode::Menu(menu) => menu.highlight,
        _ => None,
    }
}

/// Where the entry called `title` is in the open menu.
fn entry(h: &Harness, title: &str) -> usize {
    offered(h).iter().position(|t| t == title).unwrap_or_else(|| panic!("the menu has no {title:?}"))
}

/// Choose an entry with the pointer: move onto it and click.
fn choose(h: &mut Harness, title: &str) {
    let i = entry(h, title);
    h.click(Hit::MenuItem(i));
}

/// Everything the application has asked the outside for since last time.
fn asked(h: &mut Harness) -> Vec<Effect> {
    std::mem::take(&mut h.outbox)
}

// ---- what a right-click does ------------------------------------------------------

#[test]
fn a_right_click_on_a_row_selects_it_and_offers_what_can_be_done_with_it() {
    let mut h = at_w();
    right_click(&mut h, Hit::Row(3));
    assert_eq!(h.selected(), v(&["a10.rs"]), "as in Explorer, the row pointed at becomes the selection");
    assert_eq!(offered(&h), ROW_TITLES);
    assert_eq!(highlight(&h), None, "it opens with its corner at the pointer and nothing chosen");
    assert!(h.outbox.is_empty(), "opening a menu asks the outside for nothing");
    assert!(h.app.snapshot().contains("(11 entries)\n"), "{}", h.app.snapshot());
}

#[test]
fn the_menu_is_drawn_with_every_title_and_the_key_that_does_the_same() {
    let mut h = at_w();
    right_click(&mut h, Hit::Row(3));
    let texts = h.frame();
    let keys = ["Enter", "Ctrl+X", "Ctrl+C", "Ctrl+Shift+C", "F2", "Del", "Ctrl+Shift+N", "Ctrl+V", "Alt+Enter"];
    for expected in ROW_TITLES.iter().chain(&keys) {
        assert!(texts.iter().any(|t| t == expected), "{expected:?} is missing from {texts:?}");
    }
    // One region for each entry, inside the panel, in order from the top.
    let panel = h.hits.rect_of(Hit::MenuPanel).expect("the panel is on screen");
    let mut last_bottom = panel.y;
    for i in 0..ROW_TITLES.len() {
        let r = h.hits.rect_of(Hit::MenuItem(i)).expect("each entry can be pointed at");
        assert!(r.y >= last_bottom, "entry {i} overlaps the one above it");
        assert!(r.x >= panel.x && r.right() <= panel.right() && r.bottom() <= panel.bottom());
        last_bottom = r.bottom();
    }
    assert!(h.hits.rect_of(Hit::MenuItem(ROW_TITLES.len())).is_none());
}

#[test]
fn a_right_click_inside_a_selection_keeps_it_and_is_about_the_row_pointed_at() {
    let mut h = at_w();
    h.click(Hit::Row(2));
    h.click_with(Hit::Row(4), Mods::CTRL);
    assert_eq!(h.selected(), v(&["a2.rs", "b.txt"]));
    assert_eq!(h.lead().as_deref(), Some("b.txt"));

    right_click(&mut h, Hit::Row(2));
    assert_eq!(h.selected(), v(&["a2.rs", "b.txt"]), "the selection is what the menu is about");
    assert_eq!(h.lead().as_deref(), Some("a2.rs"), "and the row pointed at is the one a rename would name");

    // Delete is about all of it.
    choose(&mut h, "Delete to the Recycle Bin");
    match asked(&mut h).as_slice() {
        [Effect::Trash { paths, .. }] => assert_eq!(paths, &vec![p("/w").join("a2.rs"), p("/w").join("b.txt")]),
        other => panic!("expected one request to the Recycle Bin, got {other:?}"),
    }
}

#[test]
fn a_right_click_on_the_empty_part_of_the_list_is_about_the_folder() {
    let mut h = at_w();
    h.click(Hit::Row(2));
    let pos = below_the_rows(&h);
    right_click_at(&mut h, pos);
    assert_eq!(offered(&h), FOLDER_TITLES);
    assert!(h.selected().is_empty(), "nothing was pointed at, so nothing stays selected under the menu");

    choose(&mut h, "New folder");
    assert!(!is_open(&h));
    match asked(&mut h).as_slice() {
        [Effect::FileOp { request, .. }] => {
            assert_eq!(request, &Request::NewFolder { dir: p("/w"), name: NEW_FOLDER.to_string() });
        }
        other => panic!("expected a new folder to be asked for, got {other:?}"),
    }
}

#[test]
fn properties_is_about_the_row_in_a_rows_menu_and_about_the_folder_in_the_folders() {
    let mut h = at_w();
    right_click(&mut h, Hit::Row(3));
    choose(&mut h, "Properties");
    assert!(!is_open(&h));
    assert_eq!(asked(&mut h), vec![Effect::Shell { verb: ShellVerb::Properties, path: p("/w").join("a10.rs") }]);

    // Where nothing was pointed at, it is the folder's.
    let pos = below_the_rows(&h);
    right_click_at(&mut h, pos);
    choose(&mut h, "Properties");
    assert!(!is_open(&h));
    assert_eq!(asked(&mut h), vec![Effect::Shell { verb: ShellVerb::Properties, path: p("/w") }]);
}

#[test]
fn open_with_is_offered_for_a_file_and_greyed_for_a_folder() {
    let mut h = at_w();
    right_click(&mut h, Hit::Row(0));
    assert_eq!(h.selected(), v(&["Docs"]));
    assert!(!h.app.can(Command::OpenWith), "there is no program to choose for a folder");
    choose(&mut h, "Open with\u{2026}");
    assert!(is_open(&h), "a greyed entry does nothing, and the menu stays");
    assert!(h.outbox.is_empty());
    // The arrows pass it by, as they pass anything greyed: down from Open is
    // Show in Explorer.
    h.press(Key::Down);
    h.press(Key::Down);
    assert_eq!(highlight(&h), Some(entry(&h, "Show in Explorer")));
    h.press(Key::Escape);

    right_click(&mut h, Hit::Row(3));
    assert_eq!(h.selected(), v(&["a10.rs"]));
    choose(&mut h, "Open with\u{2026}");
    assert!(!is_open(&h));
    assert_eq!(asked(&mut h), vec![Effect::Shell { verb: ShellVerb::OpenWith, path: p("/w").join("a10.rs") }]);
}

#[test]
fn a_folder_that_fills_the_window_has_no_empty_part_and_a_row_offers_what_the_folder_needs() {
    // The first picture of the menu on a real screen was of a home folder with
    // more rows than the window had room for. The folder's own menu is on the
    // empty part of the list, and there was no empty part: New folder and
    // Paste could not be reached with the mouse at all. Every test here had
    // used a folder of six rows.
    let fs = FakeFs::default();
    fs.dir("/long", (0..200).map(|i| Entry::file(&format!("f{i:03}.txt"), Some(1), None)).collect());
    let mut h = Harness::start(fs, "/long");
    let rows = h.app.metrics().rows;
    for y in [rows.y + 1.0, rows.center_y(), rows.bottom() - 1.0] {
        let pos = Point::new(rows.center_x(), y);
        assert!(matches!(h.hits.at(pos), Some(Hit::Row(_))), "nowhere is empty, and not {pos:?}");
    }

    right_click(&mut h, Hit::Row(5));
    assert_eq!(offered(&h)[8..], ["New folder", "Paste into long", "Properties"]);
    choose(&mut h, "New folder");
    assert!(!is_open(&h));
    match asked(&mut h).as_slice() {
        [Effect::FileOp { request, .. }] => {
            assert_eq!(request, &Request::NewFolder { dir: p("/long"), name: NEW_FOLDER.to_string() });
        }
        other => panic!("expected a new folder to be asked for, got {other:?}"),
    }
}

#[test]
fn on_a_row_paste_names_the_folder_it_pastes_into_which_is_the_one_on_screen() {
    // Explorer's Paste on a folder pastes into the folder that was
    // right-clicked. Sift's pastes into the folder on screen. So on a row the
    // entry says where: a bare "Paste" would read as the first and do the
    // second.
    let mut h = at_w();
    right_click(&mut h, Hit::Row(0));
    assert_eq!(h.selected(), v(&["Docs"]), "a folder was pointed at");
    assert!(!offered(&h).iter().any(|t| t == "Paste"), "{:?}", offered(&h));
    choose(&mut h, "Paste into w");
    assert_eq!(asked(&mut h), vec![Effect::ReadClipboardFiles], "the same request Ctrl+V makes");
    h.deliver(Event::ClipboardFiles(Ok(ClipboardFiles { paths: vec![p("/x/one.txt")], cut: false })));
    match asked(&mut h).as_slice() {
        [Effect::FileOp { request: Request::Transfer { dest, .. }, .. }] => {
            assert_eq!(dest, &p("/w"), "into the folder on screen, and not into the folder pointed at");
        }
        other => panic!("expected one transfer, got {other:?}"),
    }

    // Where nothing was pointed at there is nothing to mistake it for.
    let mut h = at_w();
    let pos = below_the_rows(&h);
    right_click_at(&mut h, pos);
    choose(&mut h, "Paste");
    assert_eq!(asked(&mut h), vec![Effect::ReadClipboardFiles]);
}

#[test]
fn a_long_folder_name_is_cut_short_in_the_entry_that_names_it() {
    let long = "a folder with a name that goes on for much too long";
    let fs = FakeFs::default();
    fs.dir(&format!("/{long}"), vec![Entry::file("one.txt", Some(1), None)]);
    let mut h = Harness::start(fs, &format!("/{long}"));
    right_click(&mut h, Hit::Row(0));
    let label = paste_entry(&h);
    assert_eq!(label, format!("Paste into {}\u{2026}", &long[..23]));
    assert_eq!(label.chars().count(), "Paste into ".len() + 24);
    // And it is drawn whole: the menu is as wide as it needs.
    let texts = h.frame();
    assert!(texts.contains(&label), "{label:?} is missing from {texts:?}");

    // A name that fits is given whole.
    let mut h = Harness::start(sample_fs(), "/w/Docs");
    right_click(&mut h, Hit::Row(0));
    assert_eq!(paste_entry(&h), "Paste into Docs");
}

#[test]
fn a_right_click_outside_the_list_opens_nothing_and_does_nothing() {
    let mut h = at_w();
    h.click(Hit::Row(1));
    for hit in [Hit::Place(0), Hit::Crumb(0), Hit::PathBar, Hit::FilterBox] {
        if h.hits.rect_of(hit).is_none() {
            continue;
        }
        right_click(&mut h, hit);
        assert_eq!(h.app.mode(), &Mode::Browse, "{hit:?}");
        assert!(h.at("/w"), "a right-click on {hit:?} went somewhere");
        assert_eq!(h.selected(), v(&["src"]), "{hit:?}");
    }
    assert!(h.outbox.is_empty());
}

// ---- what an entry does -----------------------------------------------------------

#[test]
fn rename_from_the_menu_names_the_row_that_was_pointed_at() {
    let mut h = at_w();
    right_click(&mut h, Hit::Row(3));
    choose(&mut h, "Rename");
    let Mode::Rename(rename) = h.app.mode() else { panic!("the name should be being typed: {:?}", h.app.mode()) };
    assert_eq!(rename.name, "a10.rs");
    assert_eq!(rename.field.selection(), Some((0, "a10".len())), "as F2 does it: the extension is left alone");
}

#[test]
fn open_from_the_menu_opens_the_row_that_was_pointed_at() {
    let mut h = at_w();
    h.click(Hit::Row(4));
    right_click(&mut h, Hit::Row(0));
    choose(&mut h, "Open");
    assert!(h.at("/w/Docs"), "{}", h.app.snapshot());
    assert!(!is_open(&h));
}

#[test]
fn cut_copy_and_copy_path_from_the_menu_ask_what_their_keys_ask() {
    let mut h = at_w();
    right_click(&mut h, Hit::Row(1));
    choose(&mut h, "Copy");
    assert_eq!(asked(&mut h), vec![Effect::CopyFiles { paths: vec![p("/w").join("src")], cut: false }]);

    right_click(&mut h, Hit::Row(1));
    choose(&mut h, "Cut");
    assert_eq!(asked(&mut h), vec![Effect::CopyFiles { paths: vec![p("/w").join("src")], cut: true }]);

    right_click(&mut h, Hit::Row(1));
    choose(&mut h, "Copy path");
    assert_eq!(asked(&mut h), vec![Effect::CopyText(p("/w").join("src").to_string_lossy().into_owned())]);

    // For the folder, the path is the folder's own.
    let pos = below_the_rows(&h);
    right_click_at(&mut h, pos);
    choose(&mut h, "Copy path");
    assert_eq!(asked(&mut h), vec![Effect::CopyText(p("/w").to_string_lossy().into_owned())]);
}

#[test]
fn either_button_chooses_an_entry() {
    let mut h = at_w();
    right_click(&mut h, Hit::Row(3));
    let pos = centre(&h, Hit::MenuItem(entry(&h, "Rename")));
    right_click_at(&mut h, pos);
    assert!(matches!(h.app.mode(), Mode::Rename(_)), "{:?}", h.app.mode());
}

// ---- closing it -------------------------------------------------------------------

#[test]
fn escape_closes_it_and_a_click_elsewhere_closes_it_and_is_a_click_there() {
    let mut h = at_w();
    right_click(&mut h, Hit::Row(3));
    h.press(Key::Escape);
    assert_eq!(h.app.mode(), &Mode::Browse);
    assert_eq!(h.selected(), v(&["a10.rs"]), "closing a menu leaves the selection");

    // A click on another row with the menu open, as on Windows: the menu
    // closes and the row is selected.
    right_click(&mut h, Hit::Row(3));
    h.click(Hit::Row(0));
    assert_eq!(h.app.mode(), &Mode::Browse);
    assert_eq!(h.selected(), v(&["Docs"]));
    assert!(h.outbox.is_empty(), "and nothing the menu offered was done");

    // On a column header: it closes, and the list is sorted.
    right_click(&mut h, Hit::Row(3));
    h.click(Hit::Header(SortKey::Size));
    assert_eq!(h.app.mode(), &Mode::Browse);
    assert_eq!(h.app.sort().key, SortKey::Size);

    // A click on the panel between two entries is not a click elsewhere.
    right_click(&mut h, Hit::Row(3));
    let panel = h.hits.rect_of(Hit::MenuPanel).expect("the panel");
    h.click_at(Point::new(panel.x + 1.0, panel.y + 1.0), Mods::NONE);
    assert!(is_open(&h));
    assert!(h.outbox.is_empty());
}

#[test]
fn a_right_click_elsewhere_moves_the_menu_there() {
    let mut h = at_w();
    right_click(&mut h, Hit::Row(1));
    let first = h.hits.rect_of(Hit::MenuPanel).expect("the panel");

    // Row 5 is outside the first menu's panel only if the panel is not over it;
    // point well to the right of where the first one opened.
    let row = h.hits.rect_of(Hit::Row(5)).expect("row 5");
    let pos = Point::new(row.right() - 20.0, row.center_y());
    assert!(!first.contains(pos), "the test must click outside the first menu");
    right_click_at(&mut h, pos);
    assert!(is_open(&h));
    assert_eq!(h.selected(), v(&["notes.md"]));
    let second = h.hits.rect_of(Hit::MenuPanel).expect("the panel");
    assert_ne!(first, second);

    // And from a row to the empty part: the other menu, and no selection.
    let pos = below_the_rows(&h);
    assert!(!second.contains(pos), "the test must click outside the second menu");
    right_click_at(&mut h, pos);
    assert_eq!(offered(&h), FOLDER_TITLES);
    assert!(h.selected().is_empty());
}

#[test]
fn it_closes_when_the_rows_under_it_change() {
    // Read again: the rows may not be the rows it was about.
    let mut h = at_w();
    right_click(&mut h, Hit::Row(3));
    h.run_command(Command::Refresh);
    assert_eq!(h.app.mode(), &Mode::Browse);

    // Put in another order.
    right_click(&mut h, Hit::Row(3));
    h.run_command(Command::ToggleHidden);
    assert_eq!(h.app.mode(), &Mode::Browse);

    // The window resized: where it was is not where anything is.
    right_click(&mut h, Hit::Row(3));
    h.resize(700.0, 500.0);
    assert_eq!(h.app.mode(), &Mode::Browse);

    // The mouse's Back button, which goes somewhere else.
    let mut h = Harness::start(sample_fs(), "/w/Docs");
    h.run_command(Command::GoUp);
    assert!(h.at("/w"));
    right_click(&mut h, Hit::Row(3));
    h.button(PointerButton::Back, Point::new(300.0, 200.0));
    assert!(h.at("/w/Docs"));
    assert_eq!(h.app.mode(), &Mode::Browse);
}

#[test]
fn a_folder_that_arrives_under_an_open_menu_closes_it() {
    // Going up was asked for and the answer has not come. The rows on screen
    // are still the old ones, and a menu can be opened on one of them.
    let mut h = Harness::start(sample_fs(), "/w/Docs");
    h.key_no_pump(Mods::NONE, Key::Backspace);
    assert!(matches!(h.queue.as_slice(), [Effect::Load { .. }]), "{}", h.queue.len());
    let pos = centre(&h, Hit::Row(1));
    h.accept_input(InputEvent::PointerDown { pos, button: PointerButton::Secondary, mods: Mods::NONE });
    assert!(is_open(&h));
    assert_eq!(h.selected(), v(&["guide.md"]));

    // The answer comes, with other rows. A menu left open would now be about
    // them: its Delete would be a delete of something nobody pointed at.
    let answer = h.perform_next();
    h.deliver(answer);
    assert!(h.at("/w"));
    assert_eq!(h.app.mode(), &Mode::Browse);
}

// ---- the keyboard -----------------------------------------------------------------

#[test]
fn no_key_reaches_the_list_under_an_open_menu() {
    let mut h = at_w();
    right_click(&mut h, Hit::Row(3));

    // Each of these does something in the list. None may do it now, and the
    // first least of all: a Delete pressed at a menu is not a delete.
    h.press(Key::Delete);
    h.press(Key::F(2));
    h.key(Mods::CTRL, Key::Char('A'));
    h.key(Mods::CTRL, Key::Char('X'));
    h.key(Mods::CTRL_SHIFT, Key::Char('N'));
    h.press(Key::Backspace);
    h.press(Key::F(5));
    h.text("n");
    h.accept_input(InputEvent::Paste("x".to_string()));
    h.pump();

    assert!(h.outbox.is_empty(), "{:?}", h.outbox);
    assert!(is_open(&h), "and the menu is still there");
    assert!(h.at("/w"));
    assert_eq!(h.selected(), v(&["a10.rs"]));
    assert!(h.app.activity().is_none());
}

#[test]
fn the_arrows_walk_the_entries_that_can_be_chosen_and_enter_chooses_one() {
    // An empty folder: there is nothing to select, so Select all is greyed.
    let mut h = Harness::start(sample_fs(), "/w/Docs/empty");
    let pos = below_the_rows(&h);
    right_click_at(&mut h, pos);
    assert_eq!(offered(&h), FOLDER_TITLES);
    let select_all = entry(&h, "Select all");
    assert!(!h.app.can(Command::SelectAll));

    // Enter with nothing chosen chooses nothing.
    h.press(Key::Enter);
    assert!(is_open(&h));

    let mut seen = Vec::new();
    for _ in 0..FOLDER_TITLES.len() {
        h.press(Key::Down);
        seen.push(highlight(&h).expect("an arrow chooses something"));
    }
    assert_eq!(seen, vec![0, 1, 2, 4, 5, 6, 7, 0], "down from nothing is the first; the greyed one is passed over; the end wraps");
    assert!(!seen.contains(&select_all));

    h.press(Key::Up);
    assert_eq!(highlight(&h), Some(7), "up from the first is the last");
    h.press(Key::Up);
    h.press(Key::Up);
    h.press(Key::Up);
    h.press(Key::Up);
    assert_eq!(highlight(&h), Some(2), "and up passes over it too");
    h.press(Key::End);
    assert_eq!(highlight(&h), Some(7));
    h.press(Key::Home);
    assert_eq!(highlight(&h), Some(0));

    // Refresh, by Enter: the folder is read again and the menu is gone.
    h.press(Key::Down);
    h.press(Key::Down);
    assert_eq!(highlight(&h), Some(entry(&h, "Refresh")));
    let scans = h.fs.scan_count();
    h.press(Key::Enter);
    assert_eq!(h.app.mode(), &Mode::Browse);
    assert_eq!(h.fs.scan_count(), scans + 1);
}

#[test]
fn up_from_nothing_is_the_last_entry() {
    let mut h = at_w();
    right_click(&mut h, Hit::Row(3));
    h.press(Key::Up);
    assert_eq!(highlight(&h), Some(ROW_TITLES.len() - 1));
    // A key with a modifier is not one of the menu's.
    h.key(Mods::SHIFT, Key::Up);
    h.key(Mods::CTRL, Key::Home);
    assert_eq!(highlight(&h), Some(ROW_TITLES.len() - 1));
}

#[test]
fn the_pointer_and_the_keys_move_one_highlight() {
    let mut h = at_w();
    right_click(&mut h, Hit::Row(3));
    let cut = entry(&h, "Cut");
    let pos = centre(&h, Hit::MenuItem(cut));
    h.accept_input(InputEvent::PointerMove { pos });
    assert_eq!(highlight(&h), Some(cut));

    // The key goes on from where the pointer is, not from somewhere of its own.
    h.press(Key::Down);
    assert_eq!(highlight(&h), Some(cut + 1));

    // Off the entries, nothing is chosen: onto the panel's edge, then away.
    let panel = h.hits.rect_of(Hit::MenuPanel).expect("the panel");
    h.accept_input(InputEvent::PointerMove { pos: Point::new(panel.x + 1.0, panel.y + 1.0) });
    assert_eq!(highlight(&h), None);
    h.accept_input(InputEvent::PointerMove { pos });
    assert_eq!(highlight(&h), Some(cut));
    h.accept_input(InputEvent::PointerMove { pos: Point::new(2.0, 2.0) });
    assert_eq!(highlight(&h), None);
    assert!(is_open(&h), "moving away does not close it");

    // Rows under the menu do not light up as the pointer crosses them.
    let over_a_row = centre(&h, Hit::Row(0));
    h.accept_input(InputEvent::PointerMove { pos: over_a_row });
    h.frame();
    assert!(is_open(&h));
}

// ---- what cannot be chosen --------------------------------------------------------

#[test]
fn an_entry_that_cannot_be_chosen_is_greyed_does_nothing_when_clicked_and_comes_back() {
    let mut h = at_w();
    // A delete is under way: nothing else may change files until it is done.
    h.click(Hit::Row(2));
    h.press(Key::Delete);
    let id = match asked(&mut h).as_slice() {
        [Effect::Trash { id, .. }] => *id,
        other => panic!("expected one request to the Recycle Bin, got {other:?}"),
    };

    right_click(&mut h, Hit::Row(4));
    assert!(!h.app.can(Command::Rename) && !h.app.can(Command::Delete));
    assert!(!h.app.can(Command::NewFolder) && !h.app.can(Command::Paste));
    assert!(h.app.can(Command::Copy), "copying to the clipboard changes no file");

    // Clicked, a greyed entry does nothing, and says nothing: the menu stays.
    choose(&mut h, "Rename");
    assert!(is_open(&h));
    choose(&mut h, "Delete to the Recycle Bin");
    assert!(is_open(&h));
    assert!(h.outbox.is_empty());

    // The pointer over it chooses nothing, and the arrows pass it by.
    let rename = entry(&h, "Rename");
    let pos = centre(&h, Hit::MenuItem(rename));
    h.accept_input(InputEvent::PointerMove { pos });
    assert_eq!(highlight(&h), None);
    h.press(Key::End);
    assert_eq!(highlight(&h), Some(entry(&h, "Properties")), "the last that can be chosen");

    // The delete ends, and `a2.rs` is gone from the disk. The list waits for
    // the menu, as it waits for a name being typed: the rows under an open
    // menu do not move. What was greyed can be chosen again.
    h.fs.dir(
        "/w",
        vec![
            Entry::dir("Docs", None),
            Entry::dir("src", None),
            Entry::file("a10.rs", Some(20), None),
            Entry::file("b.txt", Some(300), None),
            Entry::file("notes.md", Some(2048), None),
        ],
    );
    h.deliver(Event::Trashed { id, result: Ok(Trashed { recycled: 1, stopped_by: None }) });
    h.pump();
    assert!(is_open(&h));
    assert_eq!(h.names().len(), 6, "the list is not read again under the menu");
    assert_eq!(h.selected(), v(&["b.txt"]), "and the menu is still about what it was about");
    assert!(h.app.can(Command::Rename) && h.app.can(Command::Delete));

    // Closed, the list catches up.
    h.press(Key::Escape);
    assert_eq!(h.app.mode(), &Mode::Browse);
    assert_eq!(h.names(), v(&["Docs", "src", "a10.rs", "b.txt", "notes.md"]));
}

// ---- where it is drawn ------------------------------------------------------------

/// The panel and every entry are inside the window.
fn all_inside(h: &Harness, window: Rect) {
    let panel = h.hits.rect_of(Hit::MenuPanel).expect("the panel is on screen");
    let entries = offered(h).len();
    assert!(entries > 0);
    for r in std::iter::once(panel).chain((0..entries).map(|i| h.hits.rect_of(Hit::MenuItem(i)).expect("an entry"))) {
        assert!(
            r.x >= window.x && r.y >= window.y && r.right() <= window.right() && r.bottom() <= window.bottom(),
            "{r:?} is not inside {window:?}"
        );
    }
}

#[test]
fn it_opens_at_the_pointer_and_is_moved_back_to_stay_inside_the_window() {
    let mut h = at_w();
    let window = h.app.metrics().window;

    // With room below and to the right, its corner is where the pointer is.
    let pos = centre(&h, Hit::Row(0));
    right_click_at(&mut h, pos);
    let panel = h.hits.rect_of(Hit::MenuPanel).expect("the panel");
    assert_eq!((panel.x, panel.y), (pos.x.round(), pos.y.round()));
    all_inside(&h, window);
    h.press(Key::Escape);

    // At the bottom right of the list there is room for neither.
    let rows = h.app.metrics().rows;
    let corner = Point::new(rows.right() - 3.0, rows.bottom() - 3.0);
    right_click_at(&mut h, corner);
    assert_eq!(offered(&h), FOLDER_TITLES);
    all_inside(&h, window);
    // So it goes above and to the left, as a menu on Windows does, and its
    // other corner is at the pointer. The pointer is over no entry: a second
    // click in the same place must not choose something nobody pointed at.
    let panel = h.hits.rect_of(Hit::MenuPanel).expect("the panel");
    assert_eq!((panel.right(), panel.bottom()), (corner.x.round(), corner.y.round()));
    assert!(!matches!(h.hits.at(corner), Some(Hit::MenuItem(_))), "{:?}", h.hits.at(corner));

    // The narrowest window Sift allows (MIN_WINDOW in native/src/main.rs). The
    // menu has room neither below the pointer nor above it, and is moved until
    // all of it is inside. The window is this tall because of this menu: when
    // a row's menu went from nine entries to eleven in 1.8.0 it no longer
    // fitted the 300 the window could be shrunk to, and an entry that is off
    // the window cannot be chosen. Whoever adds a twelfth meets this line.
    h.press(Key::Escape);
    h.resize(420.0, 340.0);
    let small = h.app.metrics().window;
    let rows = h.app.metrics().rows;
    right_click_at(&mut h, Point::new(rows.right() - 3.0, rows.bottom() - 3.0));
    assert_eq!(offered(&h), FOLDER_TITLES);
    all_inside(&h, small);
    h.press(Key::Escape);
    right_click(&mut h, Hit::Row(1));
    assert_eq!(offered(&h), ROW_TITLES);
    all_inside(&h, small);
}

#[test]
fn it_is_as_wide_as_its_longest_title_and_its_longest_key_together() {
    let mut h = at_w();
    let pos = below_the_rows(&h);
    right_click_at(&mut h, pos);
    let texts = h.frame();
    // Nothing is cut short: the longest title and the longest key are whole.
    for whole in ["Show or hide hidden files", "Ctrl+Shift+N", "Ctrl+Shift+C"] {
        assert!(texts.iter().any(|t| t == whole), "{whole:?} is missing from {texts:?}");
    }
    assert!(!texts.iter().any(|t| t.ends_with('\u{2026}') && t.starts_with("Show or")), "{texts:?}");
}

// ---- beside what else has the keyboard ---------------------------------------------

#[test]
fn the_wheel_does_not_move_the_list_under_a_menu() {
    let fs = FakeFs::default();
    fs.dir("/long", (0..200).map(|i| Entry::file(&format!("f{i:03}.txt"), Some(1), None)).collect());
    let mut h = Harness::start(fs, "/long");
    right_click(&mut h, Hit::Row(2));
    h.wheel(-300.0);
    assert_eq!(h.app.scroll(), 0.0, "the rows the menu is about stay where it points");
    assert!(is_open(&h));
    h.press(Key::Escape);
    h.wheel(-300.0);
    assert!(h.app.scroll() > 0.0);
}

#[test]
fn a_right_click_while_a_name_is_being_typed_keeps_the_name_and_opens_no_menu() {
    // Clicking away from a name being typed keeps it, and that is all the
    // click does. The other button is no different.
    let mut h = at_w();
    h.click(Hit::Row(3));
    h.press(Key::F(2));
    assert!(matches!(h.app.mode(), Mode::Rename(_)));
    h.text("b10");
    right_click(&mut h, Hit::Row(0));
    assert_eq!(h.app.mode(), &Mode::Browse);
    match asked(&mut h).as_slice() {
        [Effect::FileOp { request, .. }] => {
            assert_eq!(request, &Request::Rename { path: p("/w").join("a10.rs"), to: "b10.rs".to_string() });
        }
        other => panic!("expected the rename to be asked for, got {other:?}"),
    }
}

#[test]
fn the_palette_and_the_menu_are_never_open_together() {
    let mut h = at_w();
    h.key(Mods::CTRL, Key::Char('K'));
    assert!(matches!(h.app.mode(), Mode::Palette(_)));
    // A click outside the palette closes it, whichever button, and that is all.
    let window = h.app.metrics().window;
    right_click_at(&mut h, Point::new(window.right() - 5.0, window.bottom() - 40.0));
    assert_eq!(h.app.mode(), &Mode::Browse);
    right_click(&mut h, Hit::Row(1));
    assert!(is_open(&h));
    // The palette's key is a key like any other while the menu is open.
    h.key(Mods::CTRL, Key::Char('K'));
    assert!(is_open(&h));
}
