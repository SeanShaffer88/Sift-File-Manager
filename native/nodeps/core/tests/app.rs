//! The application, end to end, with no window and no disk.
//!
//! Each test drives `App` the way a user would — keys, clicks on what the last
//! frame showed, the wheel — performs the effects it asks for against an
//! in-memory file system, and checks what it ends up showing.

mod support;

use sift_core::command::{Command, Motion, REGISTRY};
use sift_core::entry::{Entry, Listing};
use sift_core::geom::Point;
use sift_core::input::{InputEvent, Key, Mods, PointerButton};
use sift_core::layout::{build, Frame, Metrics, ROW_H};
use sift_core::meta::{ColorRule, Metadata, Tag};
use sift_core::ports::{ClipboardError, ScanError, ShellError, ShellVerb};
use sift_core::scene::{DrawCmd, FixedMeasure, Hit, TextMeasure};
use sift_core::state::{Config, Effect, Event, Level, Load, Mode, Place, INLINE_ORDER_LIMIT};
use sift_core::theme::Theme;
use sift_core::view::{Listed, Model, Sort, SortKey};
use std::borrow::Cow;
use std::path::{Path, PathBuf};
use support::{sample_fs, FakeFs, Harness, T0};

const CTRL: Mods = Mods::CTRL;

fn at_w() -> Harness {
    Harness::start(sample_fs(), "/w")
}

/// Open the address bar, type over what is there, and press Enter.
fn go_to(h: &mut Harness, address: &str) {
    h.key(CTRL, Key::Char('L'));
    h.text(address);
    h.press(Key::Enter);
}

fn v(names: &[&str]) -> Vec<String> {
    names.iter().map(|s| s.to_string()).collect()
}

// ---- starting up -------------------------------------------------------------

#[test]
fn the_first_listing_arrives_as_an_event_and_is_ordered_folders_first() {
    let h = at_w();
    assert!(h.at("/w"));
    assert_eq!(h.names(), v(&["Docs", "src", "a2.rs", "a10.rs", "b.txt", "notes.md"]));
    assert_eq!(h.app.load(), &Load::Idle);
    assert_eq!(h.app.log().kinds(), vec!["navigate", "loaded"]);
    assert_eq!(h.fs.scan_count(), 1);
}

#[test]
fn the_snapshot_describes_the_state_in_stable_text() {
    let h = at_w();
    let expected = format!(
        "dir: {}\n\
         load: idle\n\
         rows: 6 of 7 | sort: Name asc | filter: \"\" | hidden: not shown\n\
         selection: 0 [] lead None anchor None\n\
         mode: browse\n\
         history: back 0 forward 0\n\
         scroll: 0\n\
         status: none\n\
         summary: 2 folders \u{00B7} 4 files \u{00B7} 6.3 KB \u{00B7} 1 hidden\n",
        Path::new("/w").display()
    );
    assert_eq!(h.app.snapshot(), expected);
}

#[test]
fn a_start_directory_that_cannot_be_read_is_reported_in_place() {
    let mut h = Harness::start(sample_fs(), "/nope");
    assert!(matches!(h.app.load(), Load::Failed { error: ScanError::NotFound { .. }, .. }));
    assert!(h.names().is_empty());
    let texts = h.frame();
    assert!(texts.iter().any(|t| t.contains("does not exist")), "{texts:?}");
    assert!(texts.iter().any(|t| t.contains("moved or deleted")), "the hint is shown too");
    // And the application still works: go somewhere that exists.
    h.click(Hit::Place(0));
    assert!(h.at("/w"));
    assert_eq!(h.app.load(), &Load::Idle);
}

// ---- navigation --------------------------------------------------------------

#[test]
fn enter_goes_in_backspace_comes_out_and_lands_on_the_folder_just_left() {
    let mut h = at_w();
    h.press(Key::Down);
    assert_eq!(h.lead().as_deref(), Some("Docs"));
    h.press(Key::Enter);
    assert!(h.at("/w/Docs"));
    assert_eq!(h.names(), v(&["empty", "guide.md", "spec.pdf"]));
    assert_eq!(h.lead(), None, "a new folder starts with nothing focused");

    h.press(Key::Backspace);
    assert!(h.at("/w"));
    assert_eq!(h.lead().as_deref(), Some("Docs"), "going up focuses where you came from");
    assert_eq!(h.selected(), v(&["Docs"]));
}

#[test]
fn history_goes_back_and_forward_and_a_new_destination_drops_the_forward_stack() {
    let mut h = at_w();
    assert!(!h.app.can(Command::GoBack));
    h.click(Hit::Place(1)); // /w/Docs
    h.press(Key::Down);
    h.press(Key::Enter); // /w/Docs/empty
    assert!(h.at("/w/Docs/empty"));

    h.key(Mods::ALT, Key::Left);
    assert!(h.at("/w/Docs"));
    assert_eq!(h.lead().as_deref(), Some("empty"), "back restores the focused row");
    h.key(Mods::ALT, Key::Left);
    assert!(h.at("/w"));
    assert!(!h.app.can(Command::GoBack));
    assert!(h.app.can(Command::GoForward));

    h.key(Mods::ALT, Key::Right);
    assert!(h.at("/w/Docs"));
    h.key(Mods::ALT, Key::Right);
    assert!(h.at("/w/Docs/empty"));
    assert!(!h.app.can(Command::GoForward));

    h.key(Mods::ALT, Key::Left);
    h.key(Mods::ALT, Key::Up); // somewhere new: /w
    assert!(h.at("/w"));
    assert!(!h.app.can(Command::GoForward), "a new destination forgets the old future");
}

#[test]
fn the_mouse_thumb_buttons_are_back_and_forward() {
    let mut h = at_w();
    h.click(Hit::Place(1));
    assert!(h.at("/w/Docs"));
    h.button(PointerButton::Back, Point::new(600.0, 300.0));
    assert!(h.at("/w"));
    h.button(PointerButton::Forward, Point::new(600.0, 300.0));
    assert!(h.at("/w/Docs"));
}

#[test]
fn breadcrumbs_navigate_and_the_current_one_refreshes_without_adding_history() {
    let mut h = Harness::start(sample_fs(), "/w/Docs");
    let labels: Vec<&str> = h.app.crumbs().iter().map(|c| c.label.as_str()).collect();
    assert_eq!(labels.len(), 3);
    assert_eq!(&labels[1..], &["w", "Docs"]);
    let scans = h.fs.scan_count();
    h.click(Hit::Crumb(2)); // where we already are
    assert!(h.at("/w/Docs"));
    assert_eq!(h.fs.scan_count(), scans + 1, "it re-reads the folder");
    assert!(!h.app.can(Command::GoBack), "but that is not a history entry");
    h.click(Hit::Crumb(1));
    assert!(h.at("/w"));
    assert!(h.app.can(Command::GoBack));
}

#[test]
fn refresh_keeps_the_focused_row_and_picks_up_changes() {
    let mut h = at_w();
    h.click(Hit::Row(4));
    assert_eq!(h.lead().as_deref(), Some("b.txt"));
    h.fs.dir(
        "/w",
        vec![Entry::file("b.txt", Some(1), Some(T0)), Entry::file("aaa.txt", Some(1), Some(T0))],
    );
    h.press(Key::F(5));
    assert_eq!(h.names(), v(&["aaa.txt", "b.txt"]));
    assert_eq!(h.lead().as_deref(), Some("b.txt"), "the same file, at its new position");
}

#[test]
fn a_failed_navigation_keeps_the_listing_reports_why_and_leaves_history_alone() {
    let mut h = at_w();
    h.fs.broken("/w/vault", ScanError::AccessDenied { path: PathBuf::from("/w/vault") });
    h.key(CTRL, Key::Char('L'));
    h.text("/w/vault");
    h.press(Key::Enter);

    assert!(h.at("/w"), "still showing the folder that worked");
    assert_eq!(h.names().len(), 6);
    assert!(matches!(h.app.load(), Load::Failed { error: ScanError::AccessDenied { .. }, .. }));
    let status = h.app.status().expect("an error is shown");
    assert_eq!(status.level, Level::Error);
    assert!(status.text.contains("access denied"), "{}", status.text);
    assert!(!h.app.can(Command::GoBack), "a place never reached is not history");
    assert_eq!(h.app.log().kinds().last(), Some(&"error"));

    // Arriving somewhere clears the complaint about not arriving.
    h.click(Hit::Place(1));
    assert!(h.at("/w/Docs"));
    assert!(h.app.status().is_none());
    assert_eq!(h.app.load(), &Load::Idle);
}

#[test]
fn an_answer_to_a_superseded_request_is_ignored_in_either_order() {
    for newest_first in [true, false] {
        let mut h = at_w();
        // Two requests in flight: Docs, then (before it answers) up to the root.
        let docs = h.hits.rect_of(Hit::Place(1)).expect("place on screen");
        let pos = Point::new(docs.center_x(), docs.center_y());
        h.accept_input(InputEvent::PointerDown { pos, button: PointerButton::Primary, mods: Mods::NONE });
        h.accept_input(InputEvent::Key { key: Key::Up, mods: Mods::ALT, repeat: false });
        assert_eq!(h.queue.len(), 2);
        let first = h.perform_next();
        let second = h.perform_next();
        if newest_first {
            h.deliver(second);
            h.deliver(first);
        } else {
            h.deliver(first);
            h.deliver(second);
        }
        assert!(h.at("/"), "only the latest request may land (newest_first={newest_first})");
        assert!(h.app.log().kinds().contains(&"stale"));
        assert_eq!(h.app.load(), &Load::Idle);
    }
}

#[test]
fn escape_abandons_a_load_in_progress_and_its_answer_is_then_stale() {
    let mut h = at_w();
    h.key_no_pump(Mods::ALT, Key::Up);
    assert!(matches!(h.app.load(), Load::Loading { .. }));
    h.key_no_pump(Mods::NONE, Key::Escape);
    assert_eq!(h.app.load(), &Load::Idle);
    h.pump();
    assert!(h.at("/w"), "the abandoned listing did not replace the current one");
}

// ---- opening files and the shell ----------------------------------------------

#[test]
fn opening_a_file_is_an_effect_and_a_shell_failure_is_reported_not_swallowed() {
    let mut h = at_w();
    h.click(Hit::Row(4));
    h.press(Key::Enter);
    let path = Path::new("/w").join("b.txt");
    assert_eq!(h.outbox, vec![Effect::Shell { verb: ShellVerb::Open, path: path.clone() }]);
    assert!(h.at("/w"), "opening a file does not navigate");
    assert_eq!(h.app.status().map(|s| s.text.as_str()), Some("Opening b.txt"));

    h.deliver(Event::ShellDone { verb: ShellVerb::Open, path, result: Err(ShellError::NoAssociation) });
    let status = h.app.status().expect("the failure is shown");
    assert_eq!(status.level, Level::Error);
    assert_eq!(
        status.text,
        "Could not open b.txt: no application is associated with this file type"
    );
}

#[test]
fn properties_and_open_with_ask_windows_for_windows_of_its_own() {
    // Two things Explorer's menu has that Sift has no window for. Each is a
    // request to the shell about one path, as Open and Show in Explorer are.
    let mut h = at_w();
    h.click(Hit::Row(4));
    assert!(h.app.can(Command::OpenWith) && h.app.can(Command::Properties));
    let file = Path::new("/w").join("b.txt");

    h.run_command(Command::OpenWith);
    assert_eq!(h.outbox, vec![Effect::Shell { verb: ShellVerb::OpenWith, path: file.clone() }]);
    h.outbox.clear();
    // Explorer's key for it.
    h.key(Mods::ALT, Key::Enter);
    assert_eq!(h.outbox, vec![Effect::Shell { verb: ShellVerb::Properties, path: file.clone() }]);
    h.outbox.clear();
    assert!(h.at("/w"), "neither goes anywhere");
    assert_eq!(h.app.mode(), &Mode::Browse, "and neither is a mode of Sift's: the window is Windows' own");

    // A folder is opened by Sift and by nothing else, so there is no program
    // to choose for one.
    h.click(Hit::Row(0));
    assert!(!h.app.can(Command::OpenWith));
    h.run_command(Command::OpenWith);
    assert!(h.outbox.is_empty(), "asked for by name, it still does nothing");
    h.run_command(Command::Properties);
    assert_eq!(h.outbox, vec![Effect::Shell { verb: ShellVerb::Properties, path: Path::new("/w").join("Docs") }]);
    h.outbox.clear();

    // What Windows says when it cannot is shown, and says what was asked.
    h.deliver(Event::ShellDone { verb: ShellVerb::Properties, path: file.clone(), result: Err(ShellError::NotFound) });
    let status = h.app.status().expect("the failure is shown");
    assert_eq!(status.level, Level::Error);
    assert_eq!(status.text, format!("Could not show the properties of b.txt: {}", ShellError::NotFound));
    h.deliver(Event::ShellDone { verb: ShellVerb::OpenWith, path: file, result: Err(ShellError::AccessDenied) });
    let status = h.app.status().expect("and so is this one");
    assert_eq!(status.text, format!("Could not choose a program for b.txt: {}", ShellError::AccessDenied));
}

#[test]
fn a_double_click_opens_and_two_slow_clicks_do_not() {
    let mut h = at_w();
    h.click(Hit::Row(1));
    assert_eq!(h.selected(), v(&["src"]));
    h.tick(200);
    h.click(Hit::Row(1));
    assert!(h.at("/w/src"), "two quick clicks on a folder enter it");

    h.click(Hit::Row(0));
    h.tick(900);
    h.click(Hit::Row(0));
    assert!(h.outbox.is_empty(), "900 ms apart is two clicks, not a double click");
    h.tick(100);
    h.click(Hit::Row(0));
    assert_eq!(h.outbox.len(), 1, "the third click pairs with the second");
}

#[test]
fn reveal_and_copy_path_act_on_the_focused_row_or_else_the_folder() {
    let mut h = at_w();
    h.key(Mods::CTRL_SHIFT, Key::Char('E'));
    assert_eq!(h.outbox, vec![Effect::Shell { verb: ShellVerb::Reveal, path: PathBuf::from("/w") }]);
    h.outbox.clear();

    h.click(Hit::Row(5));
    h.key(Mods::CTRL_SHIFT, Key::Char('C'));
    let expected = Path::new("/w").join("notes.md").to_string_lossy().into_owned();
    assert_eq!(h.outbox, vec![Effect::CopyText(expected)]);
    h.deliver(Event::Copied(Ok(())));
    assert_eq!(h.app.status().map(|s| s.text.as_str()), Some("Path copied"));
    h.deliver(Event::Copied(Err(ClipboardError::Busy)));
    assert_eq!(h.app.status().map(|s| s.level), Some(Level::Error));
}

// ---- selection ----------------------------------------------------------------

#[test]
fn click_ctrl_click_and_shift_click_follow_explorers_rules() {
    let mut h = at_w();
    h.click(Hit::Row(2));
    assert_eq!(h.selected(), v(&["a2.rs"]));
    h.click_with(Hit::Row(4), CTRL);
    assert_eq!(h.selected(), v(&["a2.rs", "b.txt"]));
    assert_eq!(h.app.snapshot().lines().last(), Some("summary: 2 folders \u{00B7} 4 files \u{00B7} 6.3 KB \u{00B7} 1 hidden | 2 selected \u{00B7} 4.3 KB"));

    // Shift extends from the anchor (the last row added) and drops the rest.
    h.click_with(Hit::Row(5), Mods::SHIFT);
    assert_eq!(h.selected(), v(&["b.txt", "notes.md"]));

    // A folder in the selection has no measured size, so no total is claimed.
    h.click_with(Hit::Row(0), CTRL);
    assert_eq!(h.selected(), v(&["Docs", "b.txt", "notes.md"]));
    assert!(h.app.snapshot().ends_with("| 3 selected\n"));
}

#[test]
fn keyboard_selection_extends_with_shift_and_select_all_and_invert_work() {
    let mut h = at_w();
    h.press(Key::Down);
    h.press(Key::Down);
    h.key(Mods::SHIFT, Key::Down);
    h.key(Mods::SHIFT, Key::Down);
    assert_eq!(h.selected(), v(&["src", "a2.rs", "a10.rs"]));
    h.key(CTRL, Key::Char('A'));
    assert_eq!(h.selected().len(), 6);
    h.key(CTRL, Key::Char('I'));
    assert!(h.selected().is_empty());
    h.press(Key::End);
    assert_eq!(h.lead().as_deref(), Some("notes.md"));
    h.press(Key::Home);
    assert_eq!(h.lead().as_deref(), Some("Docs"));
}

#[test]
fn end_with_nothing_focused_goes_to_the_last_row() {
    let mut h = at_w();
    h.press(Key::End);
    assert_eq!(h.lead().as_deref(), Some("notes.md"));
}

#[test]
fn a_right_click_selects_the_row_and_opens_its_menu() {
    // What the menu offers and does is in tests/menu.rs.
    let mut h = at_w();
    let r = h.hits.rect_of(Hit::Row(3)).expect("row on screen");
    h.button(PointerButton::Secondary, Point::new(r.center_x(), r.center_y()));
    assert_eq!(h.selected(), v(&["a10.rs"]));
    assert!(h.outbox.is_empty());
    assert!(matches!(h.app.mode(), Mode::Menu(_)), "{:?}", h.app.mode());
}

// ---- sorting and filtering ------------------------------------------------------

#[test]
fn a_header_click_sorts_a_second_click_reverses_and_the_selection_follows_the_file() {
    let mut h = at_w();
    h.click(Hit::Row(2));
    assert_eq!(h.lead().as_deref(), Some("a2.rs"));

    h.click(Hit::Header(SortKey::Size));
    assert_eq!(h.names(), v(&["Docs", "src", "a10.rs", "b.txt", "notes.md", "a2.rs"]));
    assert_eq!(h.selected(), v(&["a2.rs"]), "the same file, not the same row number");
    assert_eq!(h.app.selection().lead(), Some(5));

    h.click(Hit::Header(SortKey::Size));
    assert_eq!(h.names(), v(&["src", "Docs", "a2.rs", "notes.md", "b.txt", "a10.rs"]));
    assert_eq!(h.app.sort(), Sort { key: SortKey::Size, asc: false });
    assert_eq!(h.selected(), v(&["a2.rs"]));
}

#[test]
fn the_filter_narrows_as_you_type_and_its_keys_edit_text_rather_than_navigate() {
    let mut h = at_w();
    h.key(CTRL, Key::Char('F'));
    assert!(matches!(h.app.mode(), Mode::Filter(_)));
    h.text("rs");
    assert_eq!(h.names(), v(&["a2.rs", "a10.rs"]));
    assert!(h.app.snapshot().contains("2 of 6 match"), "of the six that are not hidden");

    // Backspace edits the filter. In the list it would have gone up a level.
    h.press(Key::Backspace);
    assert!(h.at("/w"));
    assert_eq!(h.app.filter(), "r");
    assert_eq!(h.names(), v(&["src", "a2.rs", "a10.rs"]));

    // Arrows move through the matches while the box keeps the keyboard.
    h.press(Key::Down);
    assert_eq!(h.lead().as_deref(), Some("src"));
    assert!(matches!(h.app.mode(), Mode::Filter(_)));

    // Enter hands the keyboard to the list and keeps the filter.
    h.press(Key::Enter);
    assert_eq!(h.app.mode(), &Mode::Browse);
    assert_eq!(h.names().len(), 3);
    assert!(h.at("/w"), "Enter in the filter box did not open the focused folder");

    // Escape clears the filter; the focused file stays focused.
    h.press(Key::Escape);
    assert_eq!(h.names().len(), 6);
    assert_eq!(h.lead().as_deref(), Some("src"));
}

#[test]
fn a_filter_with_no_matches_says_so_and_how_to_get_out() {
    let mut h = at_w();
    h.key(CTRL, Key::Char('F'));
    h.text("zzz");
    assert!(h.names().is_empty());
    let texts = h.frame();
    assert!(texts.iter().any(|t| t == "Nothing here matches the filter"), "{texts:?}");
    assert!(texts.iter().any(|t| t == "Press Esc to clear it"));
}

#[test]
fn escape_peels_one_layer_at_a_time() {
    let mut h = at_w();
    h.click(Hit::Row(2));
    h.key(CTRL, Key::Char('F'));
    h.text("a");
    h.press(Key::Enter);
    h.key(CTRL, Key::Char('K'));
    assert!(matches!(h.app.mode(), Mode::Palette(_)));

    h.press(Key::Escape);
    assert_eq!(h.app.mode(), &Mode::Browse, "first the palette");
    assert_eq!(h.app.filter(), "a");
    h.press(Key::Escape);
    assert_eq!(h.app.filter(), "", "then the filter");
    assert_eq!(h.selected(), v(&["a2.rs"]));
    h.press(Key::Escape);
    assert!(h.selected().is_empty(), "then the selection");
    h.press(Key::Escape);
    assert_eq!(h.names().len(), 6, "and then there is nothing left to cancel");
}

#[test]
fn hidden_entries_appear_on_request_and_an_all_hidden_folder_explains_itself() {
    let mut h = at_w();
    h.key(CTRL, Key::Char('H'));
    assert_eq!(h.names().first().map(String::as_str), Some(".git"));
    assert_eq!(h.names().len(), 7);
    h.key(CTRL, Key::Char('H'));
    assert_eq!(h.names().len(), 6);

    let fs = FakeFs::default();
    fs.dir("/h", vec![Entry::file(".only", Some(1), None)]);
    let mut h = Harness::start(fs, "/h");
    let texts = h.frame();
    assert!(texts.iter().any(|t| t == "Everything in this folder is hidden"), "{texts:?}");
}

/// What the status bar says of the folder: the last line of the snapshot.
fn summary(h: &Harness) -> String {
    let snapshot = h.app.snapshot();
    snapshot.lines().last().unwrap_or_default().trim_start_matches("summary: ").to_string()
}

#[test]
fn the_status_bar_counts_what_is_listed_and_says_how_much_is_left_out() {
    // The root of a system drive, which is where this was seen: most of what is
    // there is hidden, and nearly all the bytes are in one hidden file. The
    // status bar used to count all of it, over a list of three rows.
    let fs = FakeFs::default();
    fs.dir(
        "/c",
        vec![
            Entry::dir("Users", None),
            Entry::dir("Windows", None),
            Entry::dir("Recovery", None).with_hidden(true),
            Entry::file("tool.exe", Some(964_608), None),
            Entry::file("pagefile.sys", Some(9_000_000_000), None).with_hidden(true),
        ],
    );
    let mut h = Harness::start(fs, "/c");
    assert_eq!(h.names(), v(&["Users", "Windows", "tool.exe"]));
    assert_eq!(summary(&h), "2 folders \u{00B7} 1 file \u{00B7} 942 KB \u{00B7} 2 hidden");

    // Shown, they are counted, and nothing is said to be hidden.
    h.key(CTRL, Key::Char('H'));
    assert_eq!(h.names().len(), 5);
    assert_eq!(summary(&h), "3 folders \u{00B7} 2 files \u{00B7} 8.4 GB");
    h.key(CTRL, Key::Char('H'));
    assert_eq!(summary(&h), "2 folders \u{00B7} 1 file \u{00B7} 942 KB \u{00B7} 2 hidden");

    // A filter narrows the counts with the list. It looks among what is not
    // hidden and says so: `pagefile.sys` has an `s` in it and is not a match.
    h.key(CTRL, Key::Char('F'));
    h.text("s");
    assert_eq!(h.names(), v(&["Users", "Windows"]));
    assert_eq!(
        summary(&h),
        "2 folders \u{00B7} 0 files \u{00B7} 0 B \u{00B7} 2 of 3 match \u{00B7} 2 hidden"
    );
}

#[test]
fn a_large_folder_gets_its_counts_from_the_worker_that_orders_it() {
    let n = INLINE_ORDER_LIMIT + 1;
    let fs = FakeFs::default();
    let mut entries: Vec<Entry> =
        (0..n).map(|i| Entry::file(&format!("f{i:05}.txt"), Some(1024), None)).collect();
    entries.push(Entry::file("swap.sys", Some(5_000_000_000), None).with_hidden(true));
    fs.dir("/big", entries);
    let mut h = Harness::start(fs, "/big");
    assert_eq!(summary(&h), format!("0 folders \u{00B7} {n} files \u{00B7} 4.9 MB \u{00B7} 1 hidden"));

    // Ten names begin `f0000`. The folder is too large to be ordered on the
    // thread that draws, so the counts have to come back with the order.
    h.key(CTRL, Key::Char('F'));
    h.accept_input(InputEvent::Text("f0000".to_string()));
    assert!(matches!(h.queue.as_slice(), [Effect::Reorder { .. }]), "{:?}", h.queue.len());
    let answer = h.perform_next();
    assert!(
        matches!(answer, Event::Reordered { listed: Listed { dirs: 0, files: 10, bytes: 10_240 }, .. }),
        "the worker counts what it lists"
    );
    h.deliver(answer);
    assert_eq!(h.names().len(), 10);
    assert_eq!(
        summary(&h),
        format!("0 folders \u{00B7} 10 files \u{00B7} 10 KB \u{00B7} 10 of {n} match \u{00B7} 1 hidden")
    );
}

#[test]
fn a_large_folder_is_reordered_off_thread_and_keeps_its_old_order_until_then() {
    let n = INLINE_ORDER_LIMIT + 1;
    let fs = FakeFs::default();
    // Sizes run opposite to names, so sorting by size visibly reverses the list.
    let entries = (0..n).map(|i| Entry::file(&format!("f{i:05}.txt"), Some((n - i) as u64), None));
    fs.dir("/big", entries.collect());
    let mut h = Harness::start(fs, "/big");
    h.press(Key::Down);
    assert_eq!(h.lead().as_deref(), Some("f00000.txt"));

    // One click: the request is queued, nothing has moved yet.
    let header = h.hits.rect_of(Hit::Header(SortKey::Size)).expect("header on screen");
    let pos = Point::new(header.center_x(), header.center_y());
    let down = InputEvent::PointerDown { pos, button: PointerButton::Primary, mods: Mods::NONE };
    h.accept_input(down.clone());
    assert!(matches!(h.queue.as_slice(), [Effect::Reorder { .. }]));
    assert_eq!(h.names()[0], "f00000.txt", "the old order stays on screen");
    assert_eq!(h.app.sort(), Sort { key: SortKey::Size, asc: true }, "the header shows the request");
    assert!(h.app.snapshot().contains("sorting"));

    // A second click before the first answer: the first answer is now stale.
    h.accept_input(down);
    assert_eq!(h.queue.len(), 2);
    let first = h.perform_next();
    let second = h.perform_next();
    h.deliver(first);
    assert_eq!(h.names()[0], "f00000.txt", "a superseded order is not installed");
    h.deliver(second);
    assert_eq!(h.app.model().sort, Sort { key: SortKey::Size, asc: false });
    assert_eq!(h.names()[0], "f00000.txt", "largest first, which is the first name");
    assert!(!h.app.snapshot().contains("sorting"));

    // And ascending for real: the focused file moves to the end and stays in view.
    h.click(Hit::Header(SortKey::Size));
    assert_eq!(h.names()[n - 1], "f00000.txt");
    assert_eq!(h.app.selection().lead(), Some(n - 1));
    assert_eq!(h.selected(), v(&["f00000.txt"]));
    let max = h.app.metrics().max_scroll(n);
    assert_eq!(h.app.scroll(), max, "scrolled to keep the focused row visible");
}

// ---- the palette and the address bar ---------------------------------------------

#[test]
fn the_palette_finds_a_command_by_name_and_runs_it() {
    let mut h = at_w();
    h.key(CTRL, Key::Char('K'));
    let Mode::Palette(p) = h.app.mode() else { panic!("palette should be open") };
    assert!(p.rows.len() > 10, "an empty query lists every command");
    h.text("hid");
    let Mode::Palette(p) = h.app.mode() else { panic!("palette should be open") };
    assert_eq!(p.rows.first().map(|r| r.command), Some(Command::ToggleHidden));
    assert_eq!(p.rows.first().map(|r| r.chord.as_str()), Some("Ctrl+H"));
    h.press(Key::Enter);
    assert_eq!(h.app.mode(), &Mode::Browse);
    assert_eq!(h.names().len(), 7, "the command ran: hidden entries are shown");
    assert_eq!(h.app.status().map(|s| s.text.as_str()), Some("Showing hidden files"));
}

#[test]
fn the_palette_is_navigable_clickable_and_dismissed_by_a_click_outside() {
    let mut h = at_w();
    h.key(CTRL, Key::Char('K'));
    h.press(Key::Down);
    h.press(Key::Down);
    h.press(Key::Up);
    let Mode::Palette(p) = h.app.mode() else { panic!("palette should be open") };
    assert_eq!(p.highlight, 1);
    h.press(Key::Up);
    h.press(Key::Up);
    let Mode::Palette(p) = h.app.mode() else { panic!("palette should be open") };
    assert_eq!(p.highlight, 0, "the highlight stops at the top");

    // A click on the dimmed area closes it and does nothing else.
    h.click_at(Point::new(4.0, 300.0), Mods::NONE);
    assert_eq!(h.app.mode(), &Mode::Browse);
    assert!(h.selected().is_empty() && h.at("/w"));

    // A click on a result runs it.
    h.key(CTRL, Key::Char('K'));
    h.text("refresh");
    let scans = h.fs.scan_count();
    h.click(Hit::PaletteItem(0));
    assert_eq!(h.app.mode(), &Mode::Browse);
    assert_eq!(h.fs.scan_count(), scans + 1);

    // Ctrl+K toggles.
    h.key(CTRL, Key::Char('K'));
    h.key(CTRL, Key::Char('K'));
    assert_eq!(h.app.mode(), &Mode::Browse);
}

#[test]
fn the_address_bar_takes_absolute_relative_and_quoted_paths() {
    let mut h = at_w();
    h.key(CTRL, Key::Char('L'));
    let Mode::EditPath(f) = h.app.mode() else { panic!("address bar should be editing") };
    assert_eq!(Path::new(f.text()), Path::new("/w"));
    assert!(f.selection().is_some(), "typing replaces the old path");
    h.text("/w/Docs");
    h.press(Key::Enter);
    assert!(h.at("/w/Docs"));

    h.key(CTRL, Key::Char('L'));
    h.text("empty");
    h.press(Key::Enter);
    assert!(h.at("/w/Docs/empty"), "a relative path is taken from the current folder");
    assert!(h.frame().iter().any(|t| t == "This folder is empty"));

    h.key(CTRL, Key::Char('L'));
    h.text("  \"/w/src\" ");
    h.press(Key::Enter);
    assert!(h.at("/w/src"), "quotes from 'Copy as path' are removed");

    h.key(CTRL, Key::Char('L'));
    h.text("   ");
    h.press(Key::Enter);
    assert!(h.at("/w/src"), "an empty address goes nowhere");

    h.key(CTRL, Key::Char('L'));
    h.text("/somewhere/else");
    h.press(Key::Escape);
    assert_eq!(h.app.mode(), &Mode::Browse);
    assert!(h.at("/w/src"), "Escape abandons the edit");
}

// ---- addresses written the long way round ---------------------------------------
//
// The in-memory file system here knows a folder by its name and nothing else,
// exactly as a tag does. Asked for "/w/Docs/.." it answers that there is no such
// folder — so these tests fail if an address is ever kept the way it was typed.

#[test]
fn two_dots_in_the_address_go_where_up_goes() {
    let mut h = Harness::start(sample_fs(), "/w/Docs");
    go_to(&mut h, "..");

    assert_eq!(h.app.load(), &Load::Idle);
    assert!(h.at("/w"), "ended up in {}", h.app.dir().display());
    assert_eq!(h.names(), v(&["Docs", "src", "a2.rs", "a10.rs", "b.txt", "notes.md"]));
    let labels: Vec<&str> = h.app.crumbs().iter().map(|c| c.label.as_str()).collect();
    assert_eq!(labels.len(), 2, "the root and one folder: {labels:?}");
    assert_eq!(labels[1], "w", "and no breadcrumb called '..'");

    // Up leads further up. With the address kept as typed it led back down,
    // into the folder that had just been left.
    h.press(Key::Backspace);
    assert!(h.at("/"), "ended up in {}", h.app.dir().display());

    // And each of those was one step in the history, under its real name.
    h.key(Mods::ALT, Key::Left);
    assert!(h.at("/w"));
    h.key(Mods::ALT, Key::Left);
    assert!(h.at("/w/Docs"));
    assert!(!h.app.can(Command::GoBack));
}

#[test]
fn a_folder_reached_the_long_way_round_still_shows_its_tags() {
    let meta = Metadata::new(
        Vec::new(),
        vec![Tag { id: 1, path: "Project/Urgent".into(), color: sift_core::geom::Color::rgb(255, 107, 107) }],
        vec![("/w/b.txt".into(), vec![1]), ("/w/notes.md".into(), vec![1])],
        false,
    );
    // Every way of writing "/w" from "/w/Docs" that is not simply its name.
    let addresses =
        ["..", "../", "..//.", "empty/../..", "/w/src/..", "/w//", "/w/./", "/w/Docs/./..", "/w/Docs/.././/"];
    for address in addresses {
        let mut h = Harness::start_with(sample_fs(), "/w/Docs", meta.clone(), (1180.0, 720.0));
        let before = h.frame();
        assert_eq!(before.iter().filter(|t| *t == "Urgent").count(), 1, "only the sidebar line, to begin with");

        go_to(&mut h, address);

        assert_eq!(h.app.load(), &Load::Idle, "{address:?}");
        assert!(h.at("/w"), "{address:?} led to {}", h.app.dir().display());
        let texts = h.frame();
        assert_eq!(
            texts.iter().filter(|t| *t == "Urgent").count(),
            3,
            "{address:?}: the two tagged files show their tag, as they do when the folder is reached by name"
        );
    }
}

#[test]
fn the_folder_already_shown_written_another_way_is_refreshed_not_revisited() {
    let mut h = Harness::start(sample_fs(), "/w/Docs");
    for address in [".", "./", "../Docs", "empty/..", "/w/Docs/", "/w//Docs", "/w/src/../Docs/."] {
        let scans = h.fs.scan_count();
        go_to(&mut h, address);

        assert_eq!(h.app.load(), &Load::Idle, "{address:?}");
        assert!(h.at("/w/Docs"), "{address:?} led to {}", h.app.dir().display());
        assert_eq!(h.fs.scan_count(), scans + 1, "{address:?} reads the folder again");
        assert!(!h.app.can(Command::GoBack), "{address:?} is not somewhere new, so it is not history");
        assert_eq!(h.app.dir().as_os_str(), "/w/Docs", "{address:?} must not respell where we already are");
    }
}

#[test]
fn a_start_folder_written_the_long_way_round_is_opened_under_its_own_name() {
    let mut h = Harness::start(sample_fs(), "/w/src/../Docs/.");
    assert_eq!(h.app.load(), &Load::Idle);
    assert!(h.at("/w/Docs"), "started in {}", h.app.dir().display());
    assert_eq!(h.names(), v(&["empty", "guide.md", "spec.pdf"]));
    let labels: Vec<&str> = h.app.crumbs().iter().map(|c| c.label.as_str()).collect();
    assert_eq!(&labels[1..], &["w", "Docs"]);
    h.press(Key::Backspace);
    assert!(h.at("/w"));

    // A start folder that needs nothing is kept exactly as it was given.
    let h = at_w();
    assert_eq!(h.app.dir().as_os_str(), "/w");
}

#[test]
fn a_place_written_the_long_way_round_opens_and_is_known_by_its_own_name() {
    let places = vec![
        Place { label: "Sources".into(), path: PathBuf::from("/w/Docs/../src/.") },
        Place { label: "Plain".into(), path: PathBuf::from("/w/Docs") },
    ];
    let cfg = Config {
        start: PathBuf::from("/w"),
        places,
        meta: Metadata::default(),
        now_ms: T0,
        size: (1180.0, 720.0),
    };
    let mut h = Harness::start_from(sample_fs(), cfg);
    assert_eq!(h.app.places()[0].path, Path::new("/w/src"));
    assert_eq!(h.app.places()[1].path.as_os_str(), "/w/Docs", "one that needs nothing is not respelled");

    h.click(Hit::Place(0));
    assert_eq!(h.app.load(), &Load::Idle);
    assert!(h.at("/w/src"), "ended up in {}", h.app.dir().display());
    assert_eq!(h.names(), v(&["main.rs"]));
}

/// Drives, shares and a second separator exist only on Windows, so this can
/// only be run there. The addresses are ones a person would really type, and
/// each folder must end up spelled exactly as Explorer would show it.
#[cfg(windows)]
#[test]
fn on_windows_an_address_may_name_a_drive_or_leave_it_out() {
    let fs = FakeFs::default();
    fs.dir(r"C:\", vec![Entry::dir("Users", None), Entry::dir("Windows", None)]);
    fs.dir(r"C:\Users", vec![Entry::dir("sean", None), Entry::dir("bob", None)]);
    fs.dir(r"C:\Users\sean", vec![Entry::file("notes.txt", Some(1), Some(T0))]);
    fs.dir(r"C:\Users\bob", vec![]);
    fs.dir(r"C:\Windows", vec![]);
    fs.dir(r"D:\", vec![Entry::dir("work", None)]);
    fs.dir(r"D:\work", vec![]);
    let mut h = Harness::start(fs, r"C:\Users\sean");
    assert_eq!(h.app.load(), &Load::Idle);
    assert_eq!(h.app.dir().as_os_str(), r"C:\Users\sean");

    // Each address is typed in the folder the one before it led to.
    let steps = [
        ("..", r"C:\Users"),
        ("sean", r"C:\Users\sean"),
        (r"..\bob", r"C:\Users\bob"),
        (r"\Windows", r"C:\Windows"), // rooted but no drive: the drive we are on
        ("D:", r"D:\"),               // a bare drive: its root
        ("work", r"D:\work"),         // which is only found if the root is really there
        (r"..\..\..", r"D:\"),        // as far up as a drive goes
        ("D:work", r"D:\work"),       // no root written: from the root
        ("C:/Users/sean/../bob/", r"C:\Users\bob"),
        (r"C:\Users\\sean\.", r"C:\Users\sean"),
    ];
    for (address, expected) in steps {
        go_to(&mut h, address);
        assert_eq!(h.app.load(), &Load::Idle, "{address:?} did not find {expected:?}");
        assert_eq!(h.app.dir().as_os_str(), expected, "after typing {address:?}");
        let labels: Vec<&str> = h.app.crumbs().iter().map(|c| c.label.as_str()).collect();
        assert!(!labels.iter().any(|l| *l == ".." || *l == "."), "{address:?} left a breadcrumb {labels:?}");
    }

    // At a drive root there is one breadcrumb, the drive, and nothing above it.
    go_to(&mut h, "D:");
    let labels: Vec<&str> = h.app.crumbs().iter().map(|c| c.label.as_str()).collect();
    assert_eq!(labels, vec![r"D:\"]);
    assert!(!h.app.can(Command::GoUp));
}

/// Advances shaped like a real font's: a different width for every character,
/// and none of them a round number of pixels.
///
/// `FixedMeasure` gives every character half an em. Sums of halves are exact in
/// floating point, so a layout that is only wrong by a rounding error is never
/// wrong under it. That is how the test below could not have failed before.
struct Uneven {
    /// The display scale's part in it: the same font measures differently at
    /// 100% and at 125%.
    scale: f32,
}

impl TextMeasure for Uneven {
    fn advance(&mut self, ch: char, size: f32) -> f32 {
        // Between 0.30 and 0.80 of an em, in thousandths: the way a font states
        // its own widths.
        let units = 300 + (ch as u32).wrapping_mul(37) % 500;
        size * self.scale * units as f32 / 1000.0
    }
}

/// Each crumb's name, and what its own region of the address bar has drawn in
/// it: `None` for a crumb the bar had no room to show at all, and an empty
/// string for one that has a region with nothing in it.
fn crumbs_as_drawn(h: &Harness, measure: &mut dyn TextMeasure) -> Vec<(String, Option<String>)> {
    let (scene, hits) = build(&h.app, &Theme::dark(), measure, &Frame::default());
    h.app
        .crumbs()
        .iter()
        .enumerate()
        .map(|(i, crumb)| {
            let drawn = hits.rect_of(Hit::Crumb(i)).map(|region| {
                scene
                    .cmds
                    .iter()
                    .find_map(|c| match c {
                        DrawCmd::Text { text, clip, .. } if *clip == region => Some(text.to_string()),
                        _ => None,
                    })
                    .unwrap_or_default()
            });
            (crumb.label.clone(), drawn)
        })
        .collect()
}

/// The crumbs that are not drawn exactly as they are named.
fn crumbs_drawn_wrong(h: &Harness, measure: &mut dyn TextMeasure) -> Vec<(String, Option<String>)> {
    crumbs_as_drawn(h, measure).into_iter().filter(|(label, drawn)| drawn.as_deref() != Some(label.as_str())).collect()
}

/// The first Windows desktop to run this showed a home folder on `C:` with a
/// gap in the address bar where `C:\` belongs: the crumb was there, as wide as
/// its label, with nothing in it. The width of a crumb is its label plus
/// padding, and the label was then fitted to that width less the padding, which
/// in floating point can come back a hair narrower than the label. A long label
/// lost its end to an ellipsis; one as short as a drive's lost everything.
#[test]
fn a_crumb_with_room_is_drawn_as_it_is_named_whatever_the_font() {
    let mut wrong = Vec::new();
    for scale in [1.0f32, 1.1, 1.25, 1.5, 2.0] {
        for letter in 'A'..='Z' {
            let root = format!("{letter}:\\");
            let fs = FakeFs::default();
            fs.dir(&root, Vec::new());
            let h = Harness::start(fs, &root);
            assert_eq!(h.app.load(), &Load::Idle, "{root} opens");
            let labels: Vec<&str> = h.app.crumbs().iter().map(|c| c.label.as_str()).collect();
            assert_eq!(labels, vec![root.as_str()], "a drive's root is one crumb, named as the drive is written");
            wrong.extend(crumbs_drawn_wrong(&h, &mut Uneven { scale }).into_iter().map(|d| (scale, d)));
        }
        for dir in ["/", "/w", "/w/src", "/w/Docs/empty"] {
            let h = Harness::start(sample_fs(), dir);
            wrong.extend(crumbs_drawn_wrong(&h, &mut Uneven { scale }).into_iter().map(|d| (scale, d)));
        }
    }
    assert!(wrong.is_empty(), "(scale, (crumb, what was drawn for it)): {wrong:?}");

    // The same holds for the font the other tests use; it always did.
    let h = Harness::start(sample_fs(), "/w/Docs/empty");
    assert_eq!(h.app.crumbs().len(), 4);
    assert_eq!(crumbs_drawn_wrong(&h, &mut FixedMeasure), Vec::new());
}

/// A crumb that the end of the bar cuts short is still fitted: shortened with
/// an ellipsis, inside its region, and never drawn past it.
#[test]
fn a_crumb_the_bar_has_no_room_for_is_shortened_not_spilled() {
    let long = "a-folder-with-a-very-long-name-indeed-that-goes-on-and-on-and-on-past-any-bar";
    let dir = format!("/w/{long}");
    let fs = sample_fs();
    fs.dir(&dir, Vec::new());
    let mut h = Harness::start(fs, &dir);
    h.resize(560.0, 400.0);
    for scale in [1.0f32, 1.25, 1.5] {
        let mut m = Uneven { scale };
        let (_, hits) = build(&h.app, &Theme::dark(), &mut m, &Frame::default());
        let last = h.app.crumbs().len() - 1;
        let region = hits.rect_of(Hit::Crumb(last)).expect("the folder we are in is always shown");
        let drawn = crumbs_as_drawn(&h, &mut m);
        let (label, text) = &drawn[last];
        assert_eq!(label, long);
        let text = text.as_deref().expect("it has a region");
        assert!(text.ends_with('\u{2026}') && text.len() > 4, "{text:?} at {scale}");
        assert!(long.starts_with(text.trim_end_matches('\u{2026}')), "{text:?} is the start of the name");
        let width: f32 = text.chars().map(|c| m.advance(c, 13.0)).sum();
        assert!(width <= region.w - 16.0, "{text:?} is {width} wide in a region of {} at {scale}", region.w);
    }
}

#[test]
fn pasting_goes_through_the_clipboard_effect_into_the_focused_field() {
    let mut h = at_w();
    h.key(CTRL, Key::Char('V'));
    assert_eq!(h.outbox, vec![Effect::ReadClipboardFiles], "in the list, pasting is about files, not text");
    h.outbox.clear();

    h.key(CTRL, Key::Char('L'));
    h.key(CTRL, Key::Char('V'));
    assert_eq!(h.outbox, vec![Effect::ReadClipboard]);
    h.deliver(Event::Clipboard(Ok("/w/src\r\n".to_string())));
    let Mode::EditPath(f) = h.app.mode() else { panic!("address bar should be editing") };
    assert_eq!(f.text(), "/w/src", "the pasted text replaced the selection, minus the newline");
    h.press(Key::Enter);
    assert!(h.at("/w/src"));

    h.key(CTRL, Key::Char('F'));
    h.deliver(Event::Clipboard(Ok("main".to_string())));
    h.pump();
    assert_eq!(h.app.filter(), "main");
    h.deliver(Event::Clipboard(Err(ClipboardError::NotText)));
    assert_eq!(h.app.status().map(|s| s.level), Some(Level::Warn));
}

#[test]
fn clicking_away_from_the_address_bar_abandons_it_but_keeps_an_applied_filter() {
    let mut h = at_w();
    h.click(Hit::PathBar);
    assert!(matches!(h.app.mode(), Mode::EditPath(_)));
    h.text("/w/Docs");
    h.click(Hit::Row(0));
    assert_eq!(h.app.mode(), &Mode::Browse);
    assert!(h.at("/w"));
    assert_eq!(h.selected(), v(&["Docs"]), "the click still did what a click does");

    h.click(Hit::FilterBox);
    h.text("a");
    h.click(Hit::Row(1));
    assert_eq!(h.app.mode(), &Mode::Browse);
    assert_eq!(h.app.filter(), "a", "leaving the box does not undo the filter");
}

// ---- type-ahead ------------------------------------------------------------------

#[test]
fn typing_in_the_list_jumps_to_a_name_and_a_repeated_letter_cycles() {
    let mut h = at_w();
    h.text("n");
    assert_eq!(h.lead().as_deref(), Some("notes.md"));
    h.tick(1_500);
    h.text("a");
    assert_eq!(h.lead().as_deref(), Some("a2.rs"));
    h.text("a");
    assert_eq!(h.lead().as_deref(), Some("a10.rs"), "the same letter again moves to the next match");
    h.text("a");
    assert_eq!(h.lead().as_deref(), Some("a2.rs"), "and wraps");
    h.tick(1_500);
    h.text("s");
    h.text("r");
    assert_eq!(h.lead().as_deref(), Some("src"), "different letters spell a prefix");
    h.tick(1_500);
    h.text("zz");
    assert_eq!(h.lead().as_deref(), Some("src"), "no match leaves the focus alone");
    assert_eq!(h.app.mode(), &Mode::Browse);
}

// ---- scrolling ---------------------------------------------------------------------

fn thousand() -> Harness {
    let fs = FakeFs::default();
    fs.dir("/k", (0..1000).map(|i| Entry::file(&format!("n{i:04}.txt"), Some(1), None)).collect());
    Harness::start(fs, "/k")
}

#[test]
fn the_wheel_scrolls_and_clamps_at_both_ends() {
    let mut h = thousand();
    let max = h.app.metrics().max_scroll(1000);
    // 720 - 44 (top bar) - 26 (status) - 28 (header) = 622 px of rows.
    assert_eq!(max, 1000.0 * f64::from(ROW_H) - 622.0);
    h.wheel(-100.0);
    assert_eq!(h.app.scroll(), 100.0);
    h.wheel(1.0e9);
    assert_eq!(h.app.scroll(), 0.0);
    h.wheel(-1.0e9);
    assert_eq!(h.app.scroll(), max);
}

#[test]
fn paging_moves_by_a_viewport_and_keeps_the_focused_row_in_view() {
    let mut h = thousand();
    assert_eq!(h.app.metrics().page_rows(), 23);
    h.press(Key::Home);
    h.press(Key::PageDown);
    assert_eq!(h.app.selection().lead(), Some(23));
    // Row 23 ends at 624 px; the viewport is 622 px tall.
    assert_eq!(h.app.scroll(), 2.0);
    h.press(Key::End);
    assert_eq!(h.app.selection().lead(), Some(999));
    assert_eq!(h.app.scroll(), h.app.metrics().max_scroll(1000));
    h.press(Key::PageUp);
    assert_eq!(h.app.selection().lead(), Some(976));
    h.press(Key::Home);
    assert_eq!(h.app.scroll(), 0.0);
}

#[test]
fn the_scrollbar_thumb_can_be_dragged_and_the_track_pages() {
    let mut h = thousand();
    let thumb = h.hits.rect_of(Hit::ScrollThumb).expect("a long list has a thumb");
    let track = h.hits.rect_of(Hit::ScrollTrack).expect("and a track");
    let grab = Point::new(thumb.center_x(), thumb.center_y());
    h.accept_input(InputEvent::PointerDown { pos: grab, button: PointerButton::Primary, mods: Mods::NONE });
    h.accept_input(InputEvent::PointerMove { pos: Point::new(grab.x, track.bottom() + 500.0) });
    assert_eq!(h.app.scroll(), h.app.metrics().max_scroll(1000), "dragged past the end clamps");
    h.accept_input(InputEvent::PointerMove { pos: Point::new(grab.x, track.y - 500.0) });
    assert_eq!(h.app.scroll(), 0.0);
    h.accept_input(InputEvent::PointerUp { pos: grab, button: PointerButton::Primary });
    h.accept_input(InputEvent::PointerMove { pos: Point::new(grab.x, track.bottom()) });
    assert_eq!(h.app.scroll(), 0.0, "after release the pointer no longer drags");

    h.frame();
    h.click_at(Point::new(track.center_x(), track.bottom() - 2.0), Mods::NONE);
    assert_eq!(h.app.scroll(), 622.0, "a click on the track below the thumb pages down");
}

#[test]
fn a_short_list_has_no_scrollbar_thumb() {
    let h = at_w();
    assert_eq!(h.hits.rect_of(Hit::ScrollThumb), None);
    assert_eq!(h.app.metrics().max_scroll(6), 0.0);
}

// ---- layout ------------------------------------------------------------------------

#[test]
fn a_frame_shows_the_chrome_the_rows_and_the_status_line() {
    let mut h = at_w();
    let texts = h.frame();
    for expected in [
        "PLACES", "Workspace", "Name", "Size", "Modified", "Type", "Tags", "Docs", "notes.md",
        "2.0 KB", "Folder", "Code", "Filter", "Ctrl+F",
        "2 folders \u{00B7} 4 files \u{00B7} 6.3 KB \u{00B7} 1 hidden",
    ] {
        assert!(texts.iter().any(|t| t == expected), "{expected:?} is missing from {texts:?}");
    }
    for cmd in [Command::GoBack, Command::GoForward, Command::GoUp, Command::Refresh] {
        assert!(h.hits.rect_of(Hit::Button(cmd)).is_some(), "{cmd:?} has no button");
    }
    for key in SortKey::ALL {
        assert!(h.hits.rect_of(Hit::Header(key)).is_some(), "{key:?} has no header");
    }
    assert!(h.hits.rect_of(Hit::PathBar).is_some());
    assert!(h.hits.rect_of(Hit::FilterBox).is_some());
}

#[test]
fn only_the_visible_rows_are_laid_out_however_long_the_listing() {
    let count = |n: usize| -> (usize, usize) {
        let fs = FakeFs::default();
        fs.dir("/n", (0..n).map(|i| Entry::file(&format!("n{i:06}.txt"), Some(7), Some(T0))).collect());
        Harness::start(fs, "/n").draw_count()
    };
    let (small_all, small_text) = count(1_000);
    let (big_all, big_text) = count(100_000);
    assert_eq!(small_all, big_all, "a frame costs the same at 1,000 rows and 100,000");
    assert_eq!(small_text, big_text);
    assert!(big_text < 200, "{big_text} text runs for a 24-row viewport");
}

#[test]
fn row_text_is_borrowed_from_the_state_not_built_per_frame() {
    let h = at_w();
    let mut m = FixedMeasure;
    let (scene, _) = build(&h.app, &Theme::dark(), &mut m, &Frame::default());
    let names = h.names();
    let mut seen = 0;
    for cmd in &scene.cmds {
        if let DrawCmd::Text { text, .. } = cmd {
            if names.iter().any(|n| n == text.as_ref()) || text.as_ref() == "2.0 KB" {
                assert!(matches!(text, Cow::Borrowed(_)), "{text:?} was copied on the paint path");
                seen += 1;
            }
        }
    }
    assert!(seen >= names.len(), "every row name was checked");
}

#[test]
fn what_is_drawn_and_what_is_clickable_agree() {
    let mut h = at_w();
    h.click(Hit::Row(2));
    let theme = Theme::dark();
    let mut m = FixedMeasure;
    let (scene, hits) = build(&h.app, &theme, &mut m, &Frame::default());
    for pos in 0..h.names().len() {
        let r = hits.rect_of(Hit::Row(pos)).expect("every row is on screen");
        assert_eq!(hits.at(Point::new(r.center_x(), r.center_y())), Some(Hit::Row(pos)));
        assert_eq!(r.h, ROW_H);
    }
    // The selected row is painted in the selection colour, under its hit region.
    let selected = hits.rect_of(Hit::Row(2)).expect("row 2");
    let painted = scene.cmds.iter().any(|c| {
        matches!(c, DrawCmd::Rect { rect, color, .. } if *rect == selected && *color == theme.selected)
    });
    assert!(painted, "the selected row has no selection background");
    // Rows never spill over the header above them or the status bar below.
    let mt = h.app.metrics();
    for pos in 0..h.names().len() {
        let r = hits.rect_of(Hit::Row(pos)).expect("row");
        assert!(r.y >= mt.rows.y && r.bottom() <= mt.rows.bottom());
    }
}

#[test]
fn a_partly_scrolled_row_is_clipped_to_the_list_area() {
    let mut h = thousand();
    h.wheel(-13.0);
    let mt = h.app.metrics();
    let top = h.hits.rect_of(Hit::Row(0)).expect("the first row is half visible");
    assert_eq!((top.y, top.h), (mt.rows.y, 13.0));
    assert_eq!(h.hits.at(Point::new(top.x + 50.0, mt.rows.y - 1.0)), Some(Hit::Header(SortKey::Name)));
}

#[test]
fn metadata_colours_rows_and_lists_tags_in_the_sidebar() {
    let folder = sift_core::geom::Color::rgb(70, 211, 154);
    let meta = Metadata::new(
        vec![ColorRule { key: "/w/Docs".into(), color: folder, tint: 20 }],
        vec![
            Tag { id: 1, path: "Project/Urgent".into(), color: sift_core::geom::Color::rgb(255, 107, 107) },
            Tag { id: 2, path: "Unused".into(), color: sift_core::geom::Color::rgb(1, 1, 1) },
        ],
        vec![("/w/b.txt".into(), vec![1]), ("/w/notes.md".into(), vec![1])],
        false,
    );
    let mut h = Harness::start_with(sample_fs(), "/w", meta, (1180.0, 720.0));
    let texts = h.frame();
    assert!(texts.iter().any(|t| t == "TAGS"));
    assert_eq!(texts.iter().filter(|t| *t == "Urgent").count(), 3, "two chips and the sidebar line");
    assert!(!texts.iter().any(|t| t == "Unused"), "a tag nothing carries is not listed");

    let theme = Theme::dark();
    let mut m = FixedMeasure;
    let (scene, hits) = build(&h.app, &theme, &mut m, &Frame::default());
    let docs = hits.rect_of(Hit::Row(0)).expect("Docs row");
    let tinted = theme.surface.mix(folder, 20);
    assert!(
        scene.cmds.iter().any(|c| matches!(c, DrawCmd::Rect { rect, color, .. } if *rect == docs && *color == tinted)),
        "the coloured folder's row is washed with its colour"
    );
}

#[test]
fn any_window_size_lays_out_without_panicking() {
    let mut h = at_w();
    h.key(CTRL, Key::Char('K'));
    for (w, hgt) in [
        (0.0, 0.0),
        (1.0, 1.0),
        (200.0, 50.0),
        (559.0, 300.0),
        (560.0, 300.0),
        (4000.0, 3000.0),
        (f32::NAN, 100.0),
        (100.0, f32::INFINITY),
        (-5.0, -5.0),
    ] {
        h.resize(w, hgt);
        let mt = h.app.metrics();
        for r in [mt.window, mt.topbar, mt.sidebar, mt.header, mt.rows, mt.track, mt.status] {
            assert!(r.w >= 0.0 && r.h >= 0.0, "negative region {r:?} at {w}x{hgt}");
        }
    }
    assert!(Metrics::new(559.0, 300.0).sidebar.is_empty(), "a narrow window gives the list the room");
    assert!(!Metrics::new(560.0, 300.0).sidebar.is_empty());
}

#[test]
fn the_columns_tile_the_row_and_the_narrow_ones_keep_their_room() {
    use sift_core::view::Column;
    for w in [420.0f32, 480.0, 559.0, 560.0, 683.0, 760.0, 1180.0, 2560.0] {
        let m = Metrics::new(w, 600.0);
        let cols = Column::ALL.map(|c| m.column(c));
        // Side by side with nothing between and nothing over, from one
        // padding inside the row to one padding inside the other end.
        assert_eq!(cols[0].x, m.rows.x + 10.0, "at {w}");
        for pair in cols.windows(2) {
            assert!((pair[0].right() - pair[1].x).abs() < 0.01, "a gap or an overlap at {w}: {pair:?}");
        }
        assert!((cols[4].right() - (m.rows.right() - 10.0)).abs() < 0.01, "at {w}: {:?}", cols[4]);
        // What cannot be shortened has the room it needs, at any width a
        // window can be given.
        for (rect, column) in cols.iter().zip(Column::ALL) {
            assert!(rect.w >= 0.0, "{column:?} at {w}: {rect:?}");
            if matches!(column, Column::Size | Column::Modified | Column::Kind) {
                assert!(rect.w >= column.min_width() - 0.01, "{column:?} is {} wide at {w}", rect.w);
            }
        }
        assert!(cols[0].w >= Column::Name.min_width(), "the name keeps room at {w}: {}", cols[0].w);
    }

    // With room to spare nothing is moved: each column has its share.
    let m = Metrics::new(1180.0, 600.0);
    let inner = m.rows.w - 20.0;
    for column in Column::ALL {
        assert!((m.column(column).w - inner * column.fraction()).abs() < 0.01, "{column:?}");
    }
    // In the narrowest window the difference comes out of the tags, and the
    // name is as wide as it was.
    let m = Metrics::new(420.0, 300.0);
    let inner = m.rows.w - 20.0;
    assert!((m.column(Column::Name).w - inner * Column::Name.fraction()).abs() < 0.01);
    assert!(m.column(Column::Tags).w < inner * Column::Tags.fraction());
    // Narrower than anything Sift opens: still no negative widths and no
    // panic, and the columns still tile.
    for w in [0.0f32, 1.0, 30.0, 120.0, 200.0] {
        let m = Metrics::new(w, 300.0);
        let cols = Column::ALL.map(|c| m.column(c));
        assert!(cols.iter().all(|r| r.w >= 0.0), "at {w}: {cols:?}");
        for pair in cols.windows(2) {
            assert!((pair[0].right() - pair[1].x).abs() < 0.01, "at {w}: {pair:?}");
        }
    }
}

#[test]
fn the_loading_notice_waits_before_it_shows() {
    let mut h = Harness::start(sample_fs(), "/w/Docs/empty");
    h.key_no_pump(Mods::ALT, Key::Up);
    assert!(!h.frame().iter().any(|t| t.starts_with("Loading")), "no flash for a fast load");
    assert_eq!(h.app.next_wake_ms(), Some(150), "the window is asked back when the notice is due");
    h.tick(200);
    assert!(h.frame().iter().any(|t| t.starts_with("Loading")), "but a slow one is acknowledged");
    assert_eq!(h.app.next_wake_ms(), None, "and then there is nothing to animate: the worker will wake it");
    h.pump();
    assert!(!h.frame().iter().any(|t| t.starts_with("Loading")));
}

#[test]
fn an_idle_window_is_not_asked_to_wake_and_a_busy_one_is_told_exactly_when() {
    let mut h = at_w();
    assert_eq!(h.app.next_wake_ms(), None, "nothing on screen will change by itself");

    // A caret blinks: wake at its next flip, however far into the period we are.
    h.key(Mods::CTRL, Key::Char('L'));
    let phase = T0.rem_euclid(530);
    assert_eq!(h.app.next_wake_ms(), Some(530 - phase));
    h.tick(530 - phase);
    assert_eq!(h.app.next_wake_ms(), Some(530), "exactly on a flip, the next one is a full period away");
    h.tick(100);
    assert_eq!(h.app.next_wake_ms(), Some(430));
    h.press(Key::Escape);
    assert_eq!(h.app.next_wake_ms(), None);

    // A status message expires: wake just after it does, and it is gone.
    h.key(Mods::CTRL, Key::Char('H'));
    assert!(h.app.status().is_some());
    let wake = h.app.next_wake_ms().expect("a message is showing");
    assert_eq!(wake, 6_001);
    h.tick(wake - 1);
    assert!(h.app.status().is_some(), "not a millisecond early");
    assert_eq!(h.app.next_wake_ms(), Some(1));
    h.tick(1);
    assert!(h.app.status().is_none());
    assert_eq!(h.app.next_wake_ms(), None);
}

#[test]
fn a_notice_from_outside_is_shown_and_logged() {
    let mut h = at_w();
    h.deliver(Event::Notice { level: Level::Warn, text: "Tags were not loaded: bad header".to_string() });
    let status = h.app.status().expect("a notice is shown");
    assert_eq!((status.level, status.text.as_str()), (Level::Warn, "Tags were not loaded: bad header"));
    assert!(h.frame().iter().any(|t| t.contains("Tags were not loaded")), "it reaches the status bar");
    assert_eq!(h.app.log().last_of("notice").map(|r| r.detail.as_str()), Some("Tags were not loaded: bad header"));
    assert!(h.outbox.is_empty() && h.queue.is_empty(), "telling the user asks for nothing else");

    // An error-level notice is filed with the errors, where someone looking for
    // what went wrong will find it.
    h.deliver(Event::Notice { level: Level::Error, text: "Settings are read-only".to_string() });
    assert_eq!(h.app.log().last_of("error").map(|r| r.detail.as_str()), Some("Settings are read-only"));
}

// ---- diagnostics and robustness ------------------------------------------------------

#[test]
fn the_log_records_what_happened_in_order() {
    let mut h = at_w();
    h.press(Key::Down); // cursor movement is deliberately not logged
    h.press(Key::Enter);
    h.key(CTRL, Key::Char('L'));
    h.text("/missing");
    h.press(Key::Enter);
    assert_eq!(
        h.app.log().kinds(),
        vec!["navigate", "loaded", "command", "navigate", "loaded", "command", "navigate", "error"]
    );
    assert_eq!(h.app.log().last_of("command").map(|r| r.detail.as_str()), Some("nav.path"));
    h.key(Mods::NONE, Key::F(12));
    let texts = h.frame();
    assert!(texts.iter().any(|t| t.contains("nav.path")), "the panel shows the log");
    assert!(texts.iter().any(|t| t == "no frame samples yet"));
}

#[test]
fn messages_expire_and_errors_last_longer() {
    let mut h = at_w();
    h.key(CTRL, Key::Char('H'));
    assert!(h.app.status().is_some());
    h.tick(6_001);
    assert!(h.app.status().is_none(), "an informational message fades");

    h.deliver(Event::Copied(Err(ClipboardError::Busy)));
    h.tick(6_001);
    assert!(h.app.status().is_some(), "an error is still there");
    h.tick(6_001);
    assert!(h.app.status().is_none());
}

#[test]
fn unreadable_entries_are_counted_out_loud() {
    let mut h = at_w();
    h.key_no_pump(Mods::ALT, Key::Up);
    let Some(Effect::Load { generation, dir, .. }) = h.queue.pop() else { panic!("a load was requested") };
    let listing = Listing { dir: dir.clone(), entries: vec![Entry::dir("w", None)], unreadable: 3 };
    let model = Model::build(listing, &Metadata::default(), T0, Sort::default(), false);
    h.deliver(Event::Loaded { generation, dir, result: Ok(Box::new(model)) });
    let status = h.app.status().expect("the gap is reported");
    assert_eq!((status.level, status.text.as_str()), (Level::Warn, "3 items here could not be read"));
}

#[test]
fn every_command_runs_in_every_mode_without_panicking() {
    for setup in 0..4 {
        for spec in REGISTRY {
            let mut h = at_w();
            h.press(Key::Down);
            match setup {
                1 => h.key(CTRL, Key::Char('F')),
                2 => h.key(CTRL, Key::Char('L')),
                3 => h.key(CTRL, Key::Char('K')),
                _ => {}
            }
            let fx = h.app.run(spec.command);
            h.accept(fx);
            h.pump();
            assert_eq!(h.app.selection().len(), h.app.model().len(), "{} in setup {setup}", spec.id);
        }
    }
}

#[test]
fn commands_that_cannot_apply_do_nothing() {
    let fs = FakeFs::default();
    fs.dir("/", vec![]);
    let mut h = Harness::start(fs, "/");
    for cmd in [
        Command::GoBack,
        Command::GoForward,
        Command::GoUp,
        Command::Open,
        Command::SelectAll,
        Command::InvertSelection,
        Command::Move(Motion::Down),
        Command::Extend(Motion::End),
    ] {
        assert!(!h.app.can(cmd), "{cmd:?} should be unavailable in an empty root");
        let fx = h.app.run(cmd);
        assert!(fx.is_empty());
    }
    assert!(h.at("/"));
}

/// A long run of arbitrary input must never break an invariant, let alone panic.
#[test]
fn ten_thousand_arbitrary_inputs_keep_the_state_consistent() {
    let mut h = at_w();
    // A fixed linear congruential generator: the run is the same every time.
    let mut seed: u64 = 0x5eed_cafe;
    let mut next = move |n: u64| -> u64 {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (seed >> 33) % n
    };
    let keys = [
        Key::Enter, Key::Escape, Key::Backspace, Key::Delete, Key::Tab, Key::Space, Key::Up,
        Key::Down, Key::Left, Key::Right, Key::Home, Key::End, Key::PageUp, Key::PageDown,
        Key::F(5), Key::F(12), Key::Char('A'), Key::Char('F'), Key::Char('H'), Key::Char('I'),
        Key::Char('K'), Key::Char('L'), Key::Char('R'), Key::Char('V'), Key::Char('E'),
    ];
    let texts = ["a", "s", ".", "/w", "/w/Docs", "zz", " ", "é", "\n"];
    for step in 0..10_000u32 {
        let ev = match next(10) {
            0..=3 => {
                let mods = Mods { ctrl: next(3) == 0, shift: next(4) == 0, alt: next(6) == 0 };
                InputEvent::Key { key: keys[next(keys.len() as u64) as usize], mods, repeat: false }
            }
            4 => InputEvent::Text(texts[next(texts.len() as u64) as usize].to_string()),
            5..=7 => {
                let pos = Point::new(next(1300) as f32 - 50.0, next(800) as f32 - 40.0);
                let button = match next(8) {
                    0 => PointerButton::Secondary,
                    1 => PointerButton::Back,
                    2 => PointerButton::Forward,
                    3 => PointerButton::Middle,
                    _ => PointerButton::Primary,
                };
                let mods = Mods { ctrl: next(4) == 0, shift: next(4) == 0, alt: false };
                h.accept_input(InputEvent::PointerMove { pos });
                InputEvent::PointerDown { pos, button, mods }
            }
            8 => InputEvent::Wheel { dy: next(400) as f32 - 200.0 },
            _ => InputEvent::Resize { w: next(1600) as f32, h: next(1000) as f32 },
        };
        h.tick(next(700) as i64);
        h.accept_input(ev);
        // Sometimes let work finish, sometimes let it pile up behind newer requests.
        if next(3) != 0 {
            h.pump();
        } else {
            h.frame();
        }

        let len = h.app.model().len();
        let sel = h.app.selection();
        assert_eq!(sel.len(), len, "step {step}: selection and listing disagree on length");
        assert!(sel.count() <= len);
        assert!(sel.lead().is_none_or(|l| l < len), "step {step}: lead out of range");
        let max = h.app.metrics().max_scroll(len);
        assert!((0.0..=max).contains(&h.app.scroll()), "step {step}: scroll {} of {max}", h.app.scroll());
    }
    h.pump();
    assert!(h.outbox.iter().all(|e| !matches!(e, Effect::Load { .. } | Effect::Reorder { .. })));
}
