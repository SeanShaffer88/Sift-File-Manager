//! File operations, from the key that asks for one to the list that shows it.
//!
//! The core never touches a disk, so neither do these. A key press leaves an
//! effect in the harness's outbox; the test plays the part of whatever would
//! have carried it out — changes the in-memory file system and delivers the
//! event — and looks at what the application does with the answer.

mod support;

use sift_core::command::Command;
use sift_core::entry::Entry;
use sift_core::geom::Rect;
use sift_core::input::{InputEvent, Key, Mods};
use sift_core::layout::{build, Frame};
use sift_core::ops::{NameError, OpError, Outcome, Progress, Request, TransferKind};
use sift_core::ports::{ClipboardError, ClipboardFiles, TrashError, Trashed};
use sift_core::scene::{Cursor, DrawCmd, FixedMeasure, Hit};
use sift_core::state::{ActivityKind, Effect, Event, Level, Mode, NEW_FOLDER};
use sift_core::theme::Theme;
use std::path::PathBuf;
use support::{sample_fs, Harness, T0};

const CTRL: Mods = Mods::CTRL;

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

/// Everything the application has asked the outside for since last time.
fn asked(h: &mut Harness) -> Vec<Effect> {
    std::mem::take(&mut h.outbox)
}

/// The one file operation just asked for.
fn the_op(h: &mut Harness) -> (u64, Request) {
    match asked(h).as_slice() {
        [Effect::FileOp { id, request }] => (*id, request.clone()),
        other => panic!("expected one file operation, got {other:?}"),
    }
}

fn done(created: &[&str]) -> Outcome {
    Outcome { created: created.iter().map(|s| p(s)).collect(), ..Outcome::default() }
}

/// What `/w` holds after something has been done to it.
fn w_now(h: &Harness, extra: &[Entry], without: &[&str]) {
    let mut entries = vec![
        Entry::file("b.txt", Some(300), Some(T0 - 5_000)),
        Entry::dir("src", Some(T0 - 90_000)),
        Entry::file("a10.rs", Some(20), Some(T0 - 1_000)),
        Entry::dir("Docs", Some(T0 - 9_000_000)),
        Entry::file("a2.rs", Some(4096), None),
        Entry::dir(".git", None),
        Entry::file("notes.md", Some(2048), Some(T0 - 86_400_000)),
    ];
    entries.retain(|e| !without.contains(&e.name.as_str()));
    entries.extend(extra.iter().cloned());
    h.fs.dir("/w", entries);
}

fn status(h: &Harness) -> (Level, String) {
    let s = h.app.status().expect("a status message");
    (s.level, s.text.clone())
}

fn rename_text(h: &Harness) -> String {
    match h.app.mode() {
        Mode::Rename(r) => r.field.text().to_string(),
        other => panic!("not renaming: {other:?}"),
    }
}

// ---- new folder ----------------------------------------------------------------

#[test]
fn a_new_folder_is_asked_for_and_then_named_where_it_stands() {
    let mut h = at_w();
    h.key(Mods::CTRL_SHIFT, Key::Char('N'));
    let (id, request) = the_op(&mut h);
    assert_eq!(request, Request::NewFolder { dir: p("/w"), name: NEW_FOLDER.to_string() });
    assert_eq!(h.app.activity().map(|a| a.kind), Some(ActivityKind::NewFolder));
    assert_eq!(h.names().len(), 6, "nothing in the list changes until the disk has");

    // The name was taken, so the folder that was made is the second.
    w_now(&h, &[Entry::dir("New folder", None), Entry::dir("New folder (2)", Some(T0))], &[]);
    h.deliver(Event::OpDone { id, outcome: done(&["/w/New folder (2)"]) });
    h.pump();
    assert!(h.app.activity().is_none());
    assert_eq!(h.selected(), v(&["New folder (2)"]));
    let Mode::Rename(rename) = h.app.mode() else { panic!("the new folder should be being named") };
    assert_eq!(rename.field.text(), "New folder (2)");
    assert_eq!(rename.field.selection(), Some((0, "New folder (2)".len())), "all of it: a folder has no extension");

    // Typing replaces the name; Enter asks for the rename.
    h.text("Reports");
    h.press(Key::Enter);
    let (id, request) = the_op(&mut h);
    assert_eq!(request, Request::Rename { path: p("/w/New folder (2)"), to: "Reports".to_string() });
    assert_eq!(h.app.mode(), &Mode::Browse);
    w_now(&h, &[Entry::dir("New folder", None), Entry::dir("Reports", Some(T0))], &[]);
    h.deliver(Event::OpDone { id, outcome: done(&["/w/Reports"]) });
    h.pump();
    assert_eq!(h.selected(), v(&["Reports"]));
    assert_eq!(h.lead(), Some("Reports".to_string()));
    assert_eq!(h.app.mode(), &Mode::Browse);
}

#[test]
fn a_folder_that_could_not_be_made_is_said() {
    let mut h = at_w();
    h.run_command(Command::NewFolder);
    let (id, _) = the_op(&mut h);
    let outcome = Outcome::refused(OpError::AccessDenied { path: p("/w/New folder") });
    h.deliver(Event::OpDone { id, outcome });
    h.pump();
    assert_eq!(status(&h), (Level::Error, "Could not make a folder: access denied".to_string()));
    assert_eq!(h.app.mode(), &Mode::Browse);
    assert!(h.app.activity().is_none());
}

// ---- rename --------------------------------------------------------------------

#[test]
fn f2_types_over_the_name_and_leaves_the_extension_alone() {
    let mut h = at_w();
    h.click(Hit::Row(5));
    assert_eq!(h.lead(), Some("notes.md".to_string()));
    h.press(Key::F(2));
    let Mode::Rename(rename) = h.app.mode() else { panic!("F2 starts a rename") };
    assert_eq!((rename.name.as_str(), rename.pos), ("notes.md", 5));
    assert_eq!(rename.field.selection(), Some((0, 5)), "the name, not the extension");
    assert!(asked(&mut h).is_empty(), "nothing is asked of the disk until Enter");

    h.text("todo");
    assert_eq!(rename_text(&h), "todo.md");
    h.press(Key::Enter);
    let (id, request) = the_op(&mut h);
    assert_eq!(request, Request::Rename { path: p("/w/notes.md"), to: "todo.md".to_string() });
    assert_eq!(h.app.activity().map(|a| a.kind), Some(ActivityKind::Rename));

    w_now(&h, &[Entry::file("todo.md", Some(2048), Some(T0))], &["notes.md"]);
    h.deliver(Event::OpDone { id, outcome: done(&["/w/todo.md"]) });
    h.pump();
    assert_eq!(h.names(), v(&["Docs", "src", "a2.rs", "a10.rs", "b.txt", "todo.md"]));
    assert_eq!(h.selected(), v(&["todo.md"]));
}

#[test]
fn escape_or_an_unchanged_name_asks_for_nothing() {
    let mut h = at_w();
    h.click(Hit::Row(4));
    h.press(Key::F(2));
    h.text("something else");
    h.press(Key::Escape);
    assert_eq!(h.app.mode(), &Mode::Browse);
    assert_eq!(h.selected(), v(&["b.txt"]), "Escape left the rename, not the selection");

    h.press(Key::F(2));
    h.press(Key::Enter);
    assert_eq!(h.app.mode(), &Mode::Browse);
    // Spaces around a name are not part of it.
    h.press(Key::F(2));
    h.key(CTRL, Key::Char('A'));
    h.text("  b.txt  ");
    h.press(Key::Enter);
    assert!(asked(&mut h).is_empty());
    assert!(h.app.activity().is_none());
}

#[test]
fn a_name_that_cannot_be_used_is_said_and_the_field_stays_open() {
    let mut h = at_w();
    h.click(Hit::Row(4));
    h.press(Key::F(2));
    h.key(CTRL, Key::Char('A'));
    h.text("a/b");
    h.press(Key::Enter);
    assert!(asked(&mut h).is_empty(), "a bad name is not sent to the disk to be refused there");
    assert_eq!(status(&h), (Level::Error, format!("That name cannot be used: {}", NameError::Separator('/'))));
    assert_eq!(rename_text(&h), "a/b", "what was typed is still there to be put right");

    h.key(CTRL, Key::Char('A'));
    h.press(Key::Backspace);
    h.press(Key::Enter);
    assert_eq!(status(&h).1, format!("That name cannot be used: {}", NameError::Empty));
    h.text("c.txt");
    h.press(Key::Enter);
    let (_, request) = the_op(&mut h);
    assert_eq!(request, Request::Rename { path: p("/w/b.txt"), to: "c.txt".to_string() });
}

#[test]
fn clicking_away_from_a_name_keeps_it_and_does_nothing_else() {
    let mut h = at_w();
    h.click(Hit::Row(4));
    h.press(Key::F(2));
    h.text("renamed");
    // A click inside the field is not a click away.
    h.click(Hit::RenameBox);
    assert_eq!(rename_text(&h), "renamed.txt");
    assert_eq!(h.hits.rect_of(Hit::RenameBox).map(|_| Hit::RenameBox.cursor()), Some(Cursor::Text));

    h.click(Hit::Row(0));
    let (_, request) = the_op(&mut h);
    assert_eq!(request, Request::Rename { path: p("/w/b.txt"), to: "renamed.txt".to_string() });
    assert_eq!(h.app.mode(), &Mode::Browse);
    assert_eq!(h.selected(), v(&["b.txt"]), "the click was spent on leaving the field");
}

#[test]
fn a_failed_rename_says_why() {
    let mut h = at_w();
    h.click(Hit::Row(4));
    h.press(Key::F(2));
    h.text("notes");
    h.key(Mods::NONE, Key::End);
    h.press(Key::Enter);
    let (id, _) = the_op(&mut h);
    h.deliver(Event::OpDone { id, outcome: Outcome::refused(OpError::Exists { path: p("/w/notes.txt") }) });
    h.pump();
    assert_eq!(status(&h), (Level::Error, "Could not rename: that name is already taken".to_string()));
}

#[test]
fn pasted_text_goes_into_the_name_being_typed() {
    let mut h = at_w();
    h.click(Hit::Row(4));
    h.press(Key::F(2));
    h.accept_input(InputEvent::Paste("from the clipboard".to_string()));
    h.pump();
    assert_eq!(rename_text(&h), "from the clipboard.txt");
    assert!(asked(&mut h).is_empty(), "text pasted into a field is not a paste of files");
    // The other way a paste arrives: as the chord, answered by the platform.
    h.key(CTRL, Key::Char('V'));
    assert_eq!(asked(&mut h), vec![Effect::ReadClipboard]);
}

// ---- delete --------------------------------------------------------------------

#[test]
fn delete_sends_what_is_selected_to_the_recycle_bin() {
    let mut h = at_w();
    h.click(Hit::Row(2));
    h.click_with(Hit::Row(4), CTRL);
    assert_eq!(h.selected(), v(&["a2.rs", "b.txt"]));
    h.press(Key::Delete);
    let (id, paths) = match asked(&mut h).as_slice() {
        [Effect::Trash { id, paths }] => (*id, paths.clone()),
        other => panic!("expected one request to the Recycle Bin, got {other:?}"),
    };
    assert_eq!(paths, vec![p("/w/a2.rs"), p("/w/b.txt")]);
    let activity = h.app.activity().expect("a delete is running");
    assert_eq!((activity.kind, activity.count), (ActivityKind::Delete, 2));
    assert_eq!(activity.text, "Moving 2 items to the Recycle Bin\u{2026}");
    assert!(!h.app.can(Command::StopOperation), "the system has its own way of stopping a delete");

    w_now(&h, &[], &["a2.rs", "b.txt"]);
    h.deliver(Event::Trashed { id, result: Ok(Trashed { recycled: 2, stopped_by: None }) });
    h.pump();
    assert_eq!(status(&h), (Level::Info, "Moved 2 items to the Recycle Bin".to_string()));
    assert_eq!(h.names(), v(&["Docs", "src", "a10.rs", "notes.md"]));
    assert_eq!(h.selected(), v(&["a10.rs"]), "the focus is where the first deleted row was");
    assert!(h.app.activity().is_none());
}

#[test]
fn delete_does_nothing_without_a_selection() {
    let mut h = at_w();
    h.press(Key::Delete);
    assert!(asked(&mut h).is_empty());
    assert!(h.app.activity().is_none());
    assert!(!h.app.can(Command::Delete));
}

/// Select the row at `pos`, press Delete, and return the operation's number.
fn delete_row(h: &mut Harness, pos: usize) -> u64 {
    // Long enough after any earlier click on the row not to be the second
    // half of a double click, which would open it.
    h.tick(1_000);
    h.click(Hit::Row(pos));
    h.press(Key::Delete);
    match asked(h).as_slice() {
        [Effect::Trash { id, .. }] => *id,
        other => panic!("expected one request to the Recycle Bin, got {other:?}"),
    }
}

#[test]
fn a_delete_that_was_never_put_to_the_system_changes_nothing() {
    let mut h = at_w();
    for refusal in [
        TrashError::Unsupported,
        TrashError::NotAttached,
        TrashError::WorkerGone,
        TrashError::Overloaded { in_flight: 16 },
        TrashError::UnsafePath { path: p("b.txt") },
        // Settled before Windows is asked: no bin whose size can be read, and
        // more than the bin can hold.
        TrashError::NoBin { path: p("/w/b.txt") },
        TrashError::TooLarge { path: p("/w/b.txt"), items: 1 },
        TrashError::TooLarge { path: p("/w/b.txt"), items: 3 },
        TrashError::Os { code: 120 },
    ] {
        let id = delete_row(&mut h, 4);
        h.deliver(Event::Trashed { id, result: Err(refusal.clone()) });
        assert!(h.queue.is_empty(), "{refusal:?}: nothing happened, so there is nothing to read again");
        assert_eq!(status(&h), (Level::Error, format!("Could not delete: {refusal}")));
        assert_eq!(h.selected(), v(&["b.txt"]));
        assert!(h.app.activity().is_none());
    }
    // How far a failure inside Sift got is not known, so there the folder is
    // looked at again.
    let id = delete_row(&mut h, 4);
    h.deliver(Event::Trashed { id, result: Err(TrashError::Panicked { message: "boom".to_string() }) });
    assert_eq!(h.queue.len(), 1);
}

#[test]
fn what_the_recycle_bin_did_not_take_is_said_and_never_called_a_success() {
    // One item, named in the message.
    let mut h = at_w();
    let id = delete_row(&mut h, 5);
    assert_eq!(h.app.activity().map(|a| a.text.clone()), Some("Moving notes.md to the Recycle Bin\u{2026}".to_string()));
    w_now(&h, &[], &["notes.md"]);
    h.deliver(Event::Trashed { id, result: Ok(Trashed { recycled: 1, stopped_by: None }) });
    h.pump();
    assert_eq!(status(&h), (Level::Info, "Moved notes.md to the Recycle Bin".to_string()));

    // Windows would have destroyed it. It was stopped, and that is an error
    // in red, not a success with a footnote.
    let mut h = at_w();
    let id = delete_row(&mut h, 4);
    let stopped_by = Some(TrashError::NoBin { path: p("/w/b.txt") });
    h.deliver(Event::Trashed { id, result: Ok(Trashed { recycled: 0, stopped_by }) });
    assert_eq!(h.queue.len(), 1, "the system had it, so the folder is read again");
    h.pump();
    assert_eq!(
        status(&h),
        (Level::Error, "Nothing was deleted \u{00B7} b.txt cannot go to the Recycle Bin, and nothing is deleted outright".to_string())
    );
    assert_eq!(h.selected(), v(&["b.txt"]), "it is still there, and still selected");

    // Some went and one did not.
    let mut h = at_w();
    h.key(CTRL, Key::Char('A'));
    h.press(Key::Delete);
    let id = match asked(&mut h).as_slice() {
        [Effect::Trash { id, paths }] if paths.len() == 6 => *id,
        other => panic!("{other:?}"),
    };
    let in_use = i32::from_ne_bytes(0x8007_0020u32.to_ne_bytes());
    let stopped_by = Some(TrashError::Item { path: p("/w/b.txt"), code: in_use });
    w_now(&h, &[], &["Docs", "src", "a2.rs", "a10.rs", "notes.md"]);
    h.deliver(Event::Trashed { id, result: Ok(Trashed { recycled: 5, stopped_by }) });
    h.pump();
    assert_eq!(
        status(&h),
        (Level::Error, "Moved 5 of 6 to the Recycle Bin \u{00B7} b.txt: it is in use by another program".to_string())
    );
    assert_eq!(h.names(), v(&["b.txt"]));

    // Fewer than were asked for and no reason given is still not a success.
    let mut h = at_w();
    h.key(CTRL, Key::Char('A'));
    h.press(Key::Delete);
    let id = match asked(&mut h).as_slice() {
        [Effect::Trash { id, .. }] => *id,
        other => panic!("{other:?}"),
    };
    h.deliver(Event::Trashed { id, result: Ok(Trashed { recycled: 4, stopped_by: None }) });
    assert_eq!(status(&h), (Level::Error, "Moved 4 of 6 to the Recycle Bin".to_string()));
}

// ---- copy, cut and paste -------------------------------------------------------

#[test]
fn copy_and_cut_put_the_selection_on_the_clipboard() {
    let mut h = at_w();
    h.press(Key::Down);
    h.key(Mods::SHIFT, Key::Down);
    assert_eq!(h.selected(), v(&["Docs", "src"]));
    h.key(CTRL, Key::Char('C'));
    assert_eq!(asked(&mut h), vec![Effect::CopyFiles { paths: vec![p("/w/Docs"), p("/w/src")], cut: false }]);
    h.key(CTRL, Key::Char('X'));
    assert_eq!(asked(&mut h), vec![Effect::CopyFiles { paths: vec![p("/w/Docs"), p("/w/src")], cut: true }]);

    h.deliver(Event::FilesCopied { count: 2, cut: false, result: Ok(()) });
    assert_eq!(status(&h), (Level::Info, "2 items copied. Paste with Ctrl+V.".to_string()));
    h.deliver(Event::FilesCopied { count: 1, cut: true, result: Ok(()) });
    assert_eq!(status(&h).1, "1 item cut. Paste with Ctrl+V.");
    h.deliver(Event::FilesCopied { count: 1, cut: true, result: Err(ClipboardError::Busy) });
    assert_eq!(status(&h).0, Level::Error);

    // Copy path keeps its own chord and its own effect. The path is the
    // folder's joined with the name, with whichever separator this system
    // joins with.
    h.key(Mods::CTRL_SHIFT, Key::Char('C'));
    let path = p("/w").join("src").to_string_lossy().into_owned();
    assert_eq!(asked(&mut h), vec![Effect::CopyText(path)]);
}

#[test]
fn copy_without_a_selection_asks_for_nothing() {
    let mut h = at_w();
    h.key(CTRL, Key::Char('C'));
    h.key(CTRL, Key::Char('X'));
    assert!(asked(&mut h).is_empty());
}

#[test]
fn paste_copies_what_the_clipboard_holds_into_the_folder_on_screen() {
    let mut h = at_w();
    h.key(CTRL, Key::Char('V'));
    assert_eq!(asked(&mut h), vec![Effect::ReadClipboardFiles]);
    let files = ClipboardFiles { paths: vec![p("/x/one.txt"), p("/x/two")], cut: false };
    h.deliver(Event::ClipboardFiles(Ok(files)));
    let (id, request) = the_op(&mut h);
    assert_eq!(
        request,
        Request::Transfer { kind: TransferKind::Copy, sources: vec![p("/x/one.txt"), p("/x/two")], dest: p("/w") }
    );
    let activity = h.app.activity().expect("copying");
    assert_eq!((activity.kind, activity.text.as_str()), (ActivityKind::Copy, "Copying 2 items\u{2026}"));
    assert_eq!(activity.fraction, None);

    let progress = Progress { items_done: 3, items_total: 12, bytes_done: 1_048_576, bytes_total: 4_194_304 };
    h.deliver(Event::OpProgress { id, progress });
    let activity = h.app.activity().expect("still copying");
    assert_eq!(activity.text, "Copying 3 of 12 \u{00B7} 1.0 MB of 4.0 MB");
    assert_eq!(activity.fraction, Some(0.25));
    assert!(h.frame().iter().any(|t| t == "Copying 3 of 12 \u{00B7} 1.0 MB of 4.0 MB"), "the status bar says so");

    w_now(&h, &[Entry::file("one.txt", Some(5), Some(T0)), Entry::dir("two", Some(T0))], &[]);
    h.deliver(Event::OpDone { id, outcome: done(&["/w/one.txt", "/w/two"]) });
    h.pump();
    assert_eq!(status(&h), (Level::Info, "Copied 2 items".to_string()));
    assert_eq!(h.selected(), v(&["two", "one.txt"]), "what arrived is selected");
    assert_eq!(h.lead(), Some("two".to_string()), "and the focus is on the first of it");
    assert!(asked(&mut h).is_empty(), "a copy leaves the clipboard as it was");
}

#[test]
fn pasting_what_was_cut_moves_it_and_then_takes_it_off_the_clipboard() {
    let mut h = at_w();
    h.run_command(Command::Paste);
    assert_eq!(asked(&mut h), vec![Effect::ReadClipboardFiles]);
    h.deliver(Event::ClipboardFiles(Ok(ClipboardFiles { paths: vec![p("/x/one.txt")], cut: true })));
    let (id, request) = the_op(&mut h);
    assert_eq!(request, Request::Transfer { kind: TransferKind::Move, sources: vec![p("/x/one.txt")], dest: p("/w") });
    h.deliver(Event::OpProgress { id, progress: Progress { items_done: 0, items_total: 1, ..Progress::default() } });
    assert_eq!(h.app.activity().map(|a| a.text.clone()), Some("Moving 0 of 1".to_string()));

    w_now(&h, &[Entry::file("one.txt", Some(5), Some(T0))], &[]);
    h.deliver(Event::OpDone { id, outcome: done(&["/w/one.txt"]) });
    // The clipboard is asked to let go of exactly what was moved, and of
    // nothing it may have been given since.
    assert_eq!(asked(&mut h), vec![Effect::ForgetCut { paths: vec![p("/x/one.txt")] }]);
    h.pump();
    assert_eq!(status(&h), (Level::Info, "Moved one.txt".to_string()));
    assert_eq!(h.selected(), v(&["one.txt"]));
    // The platform's answer to that needs no telling.
    h.deliver(Event::CutForgotten(Ok(())));
    assert_eq!(status(&h).1, "Moved one.txt");
}

#[test]
fn a_paste_event_in_the_list_is_a_paste_of_files() {
    // Where the window layer has already read the clipboard's text, the
    // paste arrives as that text. In the list it still means the files.
    let mut h = at_w();
    h.accept_input(InputEvent::Paste("some text that came with them".to_string()));
    assert_eq!(asked(&mut h), vec![Effect::ReadClipboardFiles]);
}

#[test]
fn a_clipboard_with_no_files_or_no_answer_is_said_and_starts_nothing() {
    let mut h = at_w();
    h.key(CTRL, Key::Char('V'));
    asked(&mut h);
    h.deliver(Event::ClipboardFiles(Ok(ClipboardFiles::default())));
    assert_eq!(status(&h), (Level::Info, "Nothing to paste: the clipboard holds no files".to_string()));
    assert!(asked(&mut h).is_empty());

    h.key(CTRL, Key::Char('V'));
    asked(&mut h);
    h.deliver(Event::ClipboardFiles(Err(ClipboardError::Unsupported)));
    assert_eq!(status(&h).0, Level::Warn);
    assert!(asked(&mut h).is_empty());

    // An answer nobody is waiting for is not acted on.
    h.deliver(Event::ClipboardFiles(Ok(ClipboardFiles { paths: vec![p("/x/one.txt")], cut: false })));
    assert!(asked(&mut h).is_empty());
    assert!(h.app.activity().is_none());
}

#[test]
fn a_paste_lands_in_the_folder_it_was_asked_for_in() {
    let mut h = at_w();
    h.key_no_pump(CTRL, Key::Char('V'));
    asked(&mut h);
    // The clipboard is slow, and meanwhile the user has gone into Docs.
    h.click(Hit::Row(0));
    h.click(Hit::Row(0));
    assert!(h.at("/w/Docs"));
    h.deliver(Event::ClipboardFiles(Ok(ClipboardFiles { paths: vec![p("/x/one.txt")], cut: false })));
    let (id, request) = the_op(&mut h);
    assert_eq!(request, Request::Transfer { kind: TransferKind::Copy, sources: vec![p("/x/one.txt")], dest: p("/w") });
    h.deliver(Event::OpDone { id, outcome: done(&["/w/one.txt"]) });
    h.pump();
    assert!(h.at("/w/Docs"), "finishing does not drag the view back");
    assert!(h.selected().is_empty(), "and nothing here is selected for something that arrived elsewhere");
    assert_eq!(status(&h).1, "Copied one.txt");
}

#[test]
fn how_a_copy_ended_is_said_in_one_line() {
    let cases: Vec<(Outcome, Level, &str)> = vec![
        (Outcome { renamed: 1, ..done(&["/w/a (2).txt", "/w/b"]) }, Level::Info, "Copied 2 items \u{00B7} 1 renamed to keep both"),
        (Outcome { untouched: 2, ..Outcome::default() }, Level::Info, "Nothing to copy \u{00B7} 2 already here"),
        (
            Outcome { cancelled: true, ..done(&["/w/a.txt"]) },
            Level::Warn,
            "Stopped: 1 of 3 copied",
        ),
        (
            {
                let mut out = done(&["/w/a.txt"]);
                out.fail(OpError::AccessDenied { path: p("/x/deep/locked.bin") });
                out.fail(OpError::NotFound { path: p("/x/gone") });
                out
            },
            Level::Error,
            "Copied a.txt \u{00B7} locked.bin: access denied (and 1 more)",
        ),
        (
            Outcome::refused(OpError::IntoItself { path: p("/x/folder") }),
            Level::Error,
            "Could not copy \u{00B7} folder: the destination is inside it",
        ),
    ];
    for (outcome, level, text) in cases {
        let mut h = at_w();
        h.key(CTRL, Key::Char('V'));
        asked(&mut h);
        let paths = vec![p("/x/a.txt"), p("/x/b"), p("/x/c")];
        h.deliver(Event::ClipboardFiles(Ok(ClipboardFiles { paths, cut: false })));
        let (id, _) = the_op(&mut h);
        h.deliver(Event::OpDone { id, outcome });
        h.pump();
        assert_eq!(status(&h), (level, text.to_string()));
    }
}

// ---- one at a time, and stopping -------------------------------------------------

/// A paste of three things, running: a copy, or a move of what was cut.
fn pasting(cut: bool) -> (Harness, u64) {
    let mut h = at_w();
    h.key(CTRL, Key::Char('V'));
    asked(&mut h);
    let paths = vec![p("/x/a.txt"), p("/x/b"), p("/x/c")];
    h.deliver(Event::ClipboardFiles(Ok(ClipboardFiles { paths, cut })));
    let (id, _) = the_op(&mut h);
    (h, id)
}

fn copying() -> (Harness, u64) {
    pasting(false)
}

#[test]
fn a_second_operation_waits_for_the_first_and_says_so() {
    let (mut h, _) = copying();
    h.click(Hit::Row(4));
    for (mods, key) in [(Mods::NONE, Key::Delete), (Mods::NONE, Key::F(2)), (Mods::CTRL_SHIFT, Key::Char('N')), (CTRL, Key::Char('V'))] {
        h.key(mods, key);
        assert!(asked(&mut h).is_empty(), "{key:?} started something while a copy was running");
        assert_eq!(status(&h), (Level::Warn, "Wait for the operation in progress to finish, or stop it".to_string()));
        assert_eq!(h.app.mode(), &Mode::Browse);
        h.tick(20_000);
    }
    // Putting something on the clipboard changes no file, and is allowed.
    h.key(CTRL, Key::Char('C'));
    assert_eq!(asked(&mut h), vec![Effect::CopyFiles { paths: vec![p("/w/b.txt")], cut: false }]);
}

#[test]
fn escape_reaches_a_running_operation_after_the_selection() {
    let (mut h, id) = copying();
    h.click(Hit::Row(4));
    h.press(Key::Escape);
    assert!(h.selected().is_empty(), "the first Escape clears the selection");
    assert!(asked(&mut h).is_empty());
    h.press(Key::Escape);
    assert_eq!(asked(&mut h), vec![Effect::StopOp { id }]);
    let activity = h.app.activity().expect("still running until it answers");
    assert!(activity.stopping);
    assert_eq!(activity.text, "Stopping\u{2026}");
    // Asked once. More Escapes do not ask again, and progress does not unsay it.
    h.press(Key::Escape);
    h.deliver(Event::OpProgress { id, progress: Progress { items_done: 1, items_total: 3, ..Progress::default() } });
    assert!(asked(&mut h).is_empty());
    assert_eq!(h.app.activity().map(|a| a.text.clone()), Some("Stopping\u{2026}".to_string()));

    h.deliver(Event::OpDone { id, outcome: Outcome { cancelled: true, ..done(&["/w/a.txt"]) } });
    h.pump();
    assert!(h.app.activity().is_none());
    assert_eq!(status(&h), (Level::Warn, "Stopped: 1 of 3 copied".to_string()));
}

#[test]
fn the_status_bar_has_a_stop_button_for_as_long_as_there_is_something_to_stop() {
    let stop = Hit::Button(Command::StopOperation);
    let (mut h, id) = copying();
    let texts = h.frame();
    assert!(texts.iter().any(|t| t == "Stop"), "{texts:?}");
    let button = h.hits.rect_of(stop).expect("a Stop button");
    let bar = h.app.metrics().status;
    assert!(button.y >= bar.y && button.bottom() <= bar.bottom() && button.right() <= bar.right(), "{button:?}");
    // It is there whatever the text beside it is saying.
    h.click(Hit::Row(4));
    h.press(Key::Delete);
    assert_eq!(status(&h).0, Level::Warn);
    assert!(h.hits.rect_of(stop).is_some());

    h.click(stop);
    assert_eq!(asked(&mut h), vec![Effect::StopOp { id }]);
    let texts = h.frame();
    assert_eq!(h.hits.rect_of(stop), None, "it has been asked; there is nothing left to click");
    assert!(!texts.iter().any(|t| t == "Stop"));

    // A delete is in the system's hands. There is no button that would
    // claim otherwise.
    let mut h = at_w();
    delete_row(&mut h, 4);
    let texts = h.frame();
    assert_eq!(h.hits.rect_of(stop), None);
    assert!(!texts.iter().any(|t| t == "Stop"));
    h.press(Key::Escape);
    h.press(Key::Escape);
    assert!(asked(&mut h).is_empty(), "and Escape does not pretend to stop it either");
    assert!(h.app.activity().is_some());
}

#[test]
fn only_a_copy_or_a_move_is_offered_to_be_stopped() {
    let stop = Hit::Button(Command::StopOperation);
    // Making a folder and renaming are one call to the system each. There
    // is nothing between two steps to stop at, so nothing offers to.
    let mut h = at_w();
    h.run_command(Command::NewFolder);
    let (_, request) = the_op(&mut h);
    assert!(matches!(request, Request::NewFolder { .. }));
    let texts = h.frame();
    assert!(texts.iter().any(|t| t == "Making a folder\u{2026}"), "{texts:?}");
    assert!(!h.app.can(Command::StopOperation));
    assert_eq!(h.hits.rect_of(stop), None);
    h.press(Key::Escape);
    assert!(asked(&mut h).is_empty(), "Escape has nothing to stop either");
    // And what is said to a second request does not suggest it.
    h.click(Hit::Row(4));
    h.press(Key::Delete);
    assert_eq!(status(&h), (Level::Warn, "Wait for the operation in progress to finish".to_string()));

    let mut h = at_w();
    h.click(Hit::Row(4));
    h.press(Key::F(2));
    h.text("draft");
    h.press(Key::Enter);
    let (_, request) = the_op(&mut h);
    assert!(matches!(request, Request::Rename { .. }));
    h.frame();
    assert!(!h.app.can(Command::StopOperation));
    assert_eq!(h.hits.rect_of(stop), None);

    // A copy and a move are many steps, and both can be stopped.
    for cut in [false, true] {
        let (mut h, _) = pasting(cut);
        h.frame();
        assert!(h.app.can(Command::StopOperation));
        assert!(h.hits.rect_of(stop).is_some());
    }
}

#[test]
fn a_move_that_did_not_finish_leaves_the_clipboard_alone() {
    // Stopped, or with something that failed: pasting again finishes the
    // job, so the list of what was cut stays where it is.
    for outcome in [
        Outcome { cancelled: true, ..done(&["/w/a.txt"]) },
        {
            let mut out = done(&["/w/a.txt", "/w/b"]);
            out.fail(OpError::AccessDenied { path: p("/x/c") });
            out
        },
        Outcome { untouched: 3, ..Outcome::default() },
    ] {
        let (mut h, id) = pasting(true);
        h.deliver(Event::OpDone { id, outcome });
        assert!(asked(&mut h).is_empty());
    }
    let (mut h, id) = pasting(true);
    h.deliver(Event::OpDone { id, outcome: done(&["/w/a.txt", "/w/b", "/w/c"]) });
    assert_eq!(asked(&mut h), vec![Effect::ForgetCut { paths: vec![p("/x/a.txt"), p("/x/b"), p("/x/c")] }]);
    // A copy has nothing to forget.
    let (mut h, id) = pasting(false);
    h.deliver(Event::OpDone { id, outcome: done(&["/w/a.txt", "/w/b", "/w/c"]) });
    assert!(asked(&mut h).is_empty());
}

#[test]
fn a_key_with_nothing_to_act_on_stays_quiet_while_an_operation_runs() {
    let (mut h, _) = copying();
    // Nothing is selected, so Delete and F2 mean nothing, busy or not.
    h.press(Key::Delete);
    h.press(Key::F(2));
    assert!(h.app.status().is_none(), "{:?}", h.app.status());
    assert!(asked(&mut h).is_empty());
}

#[test]
fn starting_an_operation_takes_the_status_bar_over() {
    let mut h = at_w();
    h.click(Hit::Row(4));
    h.key(CTRL, Key::Char('C'));
    asked(&mut h);
    h.deliver(Event::FilesCopied { count: 1, cut: false, result: Ok(()) });
    assert_eq!(status(&h).1, "1 item copied. Paste with Ctrl+V.");
    // Pasting straight away: what is on screen must be the copy's progress,
    // not the message from a moment ago.
    h.key(CTRL, Key::Char('V'));
    asked(&mut h);
    h.deliver(Event::ClipboardFiles(Ok(ClipboardFiles { paths: vec![p("/w/b.txt")], cut: false })));
    assert!(h.app.status().is_none());
    assert!(h.frame().iter().any(|t| t == "Copying 1 item\u{2026}"));
}

#[test]
fn an_answer_about_another_operation_is_not_taken_for_this_one() {
    let (mut h, id) = copying();
    h.deliver(Event::OpDone { id: id + 40, outcome: done(&["/w/a.txt"]) });
    h.deliver(Event::Trashed { id: id + 40, result: Ok(Trashed { recycled: 3, stopped_by: None }) });
    assert_eq!(h.app.activity().map(|a| a.id), Some(id));
    assert!(h.queue.is_empty());
    assert!(h.app.status().is_none());
}

// ---- the list afterwards -------------------------------------------------------

#[test]
fn the_list_is_not_read_again_under_someone_who_is_typing() {
    let (mut h, id) = copying();
    h.key(CTRL, Key::Char('F'));
    h.text("a");
    assert!(matches!(h.app.mode(), Mode::Filter(_)));
    w_now(&h, &[Entry::file("a.txt", Some(5), Some(T0))], &[]);
    h.deliver(Event::OpDone { id, outcome: done(&["/w/a.txt"]) });
    assert!(h.queue.is_empty(), "a reload now would take the filter box away mid-word");
    assert!(matches!(h.app.mode(), Mode::Filter(_)));
    h.text("1");
    assert_eq!(h.app.filter(), "a1");

    // Back in the list, it catches up, and the filter is still on.
    h.press(Key::Enter);
    assert_eq!(h.app.mode(), &Mode::Browse);
    assert_eq!(h.app.filter(), "a1");
    assert_eq!(h.names(), v(&["a10.rs"]));
    h.press(Key::Escape);
    assert!(h.names().contains(&"a.txt".to_string()), "and the list it shows is the new one");
}

#[test]
fn a_filter_stays_on_after_an_operation_unless_it_would_hide_the_result() {
    let mut h = at_w();
    h.key(CTRL, Key::Char('F'));
    h.text("a");
    h.press(Key::Enter);
    assert_eq!(h.names(), v(&["a2.rs", "a10.rs"]));

    // Deleting one of the matches leaves the filter where it was.
    h.click(Hit::Row(0));
    h.press(Key::Delete);
    let id = match asked(&mut h).as_slice() {
        [Effect::Trash { id, .. }] => *id,
        other => panic!("{other:?}"),
    };
    w_now(&h, &[], &["a2.rs"]);
    h.deliver(Event::Trashed { id, result: Ok(Trashed { recycled: 1, stopped_by: None }) });
    h.pump();
    assert_eq!(h.app.filter(), "a");
    assert_eq!(h.names(), v(&["a10.rs"]));
    assert_eq!(h.selected(), v(&["a10.rs"]));

    // A new folder does not match "a". Showing it matters more than the filter.
    h.run_command(Command::NewFolder);
    let (id, _) = the_op(&mut h);
    w_now(&h, &[Entry::dir("New folder", Some(T0))], &["a2.rs"]);
    h.deliver(Event::OpDone { id, outcome: done(&["/w/New folder"]) });
    h.pump();
    assert_eq!(h.app.filter(), "");
    assert_eq!(rename_text(&h), "New folder");

    // Refresh keeps a filter too.
    h.press(Key::Escape);
    h.key(CTRL, Key::Char('F'));
    h.text("doc");
    h.press(Key::Enter);
    h.press(Key::F(5));
    assert_eq!((h.app.filter(), h.names()), ("doc", v(&["Docs"])));
}

// ---- what is drawn ----------------------------------------------------------------

#[test]
fn the_name_being_typed_is_drawn_over_its_row() {
    let mut h = at_w();
    h.click(Hit::Row(4));
    h.press(Key::F(2));
    h.text("draft");
    let texts = h.frame();
    assert!(texts.iter().any(|t| t == "draft.txt"), "the field's text is drawn: {texts:?}");
    assert!(!texts.iter().any(|t| t == "b.txt"), "and the old name is not drawn under it");
    let row = h.hits.rect_of(Hit::Row(4)).expect("the row");
    let field = h.hits.rect_of(Hit::RenameBox).expect("the field");
    let inside = |outer: Rect, inner: Rect| {
        inner.x >= outer.x && inner.right() <= outer.right() && inner.y >= outer.y && inner.bottom() <= outer.bottom()
    };
    assert!(inside(row, field), "{field:?} is inside {row:?}");
    assert_eq!(h.hits.at(sift_core::geom::Point::new(field.center_x(), field.center_y())), Some(Hit::RenameBox));
    // The caret blinks, so the window has to wake for it.
    assert!(h.app.next_wake_ms().is_some());
}

#[test]
fn progress_is_a_line_along_the_status_bar_as_long_as_what_is_done() {
    let (mut h, id) = copying();
    let theme = Theme::dark();
    let bar = |h: &Harness| -> Option<f32> {
        let mut m = FixedMeasure;
        let (scene, _) = build(&h.app, &theme, &mut m, &Frame::default());
        let status = h.app.metrics().status;
        scene.cmds.iter().find_map(|c| match c {
            DrawCmd::Rect { rect, color, .. } if rect.y == status.y && rect.h == 2.0 && *color == theme.accent => {
                Some(rect.w / status.w)
            }
            _ => None,
        })
    };
    assert_eq!(bar(&h), None, "before anything is known there is no measured line");
    h.deliver(Event::OpProgress { id, progress: Progress { items_done: 1, items_total: 4, bytes_done: 30, bytes_total: 120 } });
    assert_eq!(bar(&h), Some(0.25));
    // Without sizes, the count of items is the best there is.
    h.deliver(Event::OpProgress { id, progress: Progress { items_done: 2, items_total: 4, ..Progress::default() } });
    assert_eq!(bar(&h), Some(0.5));
    h.deliver(Event::OpDone { id, outcome: done(&[]) });
    assert_eq!(bar(&h), None);
}

#[test]
fn the_state_as_text_names_a_rename_and_a_running_operation() {
    let (mut h, _) = copying();
    assert!(h.app.snapshot().contains("activity: Copying 3 items\u{2026}\n"), "{}", h.app.snapshot());
    let mut h2 = at_w();
    h2.click(Hit::Row(4));
    h2.press(Key::F(2));
    assert!(h2.app.snapshot().contains("mode: rename \"b.txt\" as \"b.txt\"\n"), "{}", h2.app.snapshot());
    h.press(Key::Escape);
}

// ---- the field and the filter when the list changes under them ----------------------

#[test]
fn a_name_being_typed_stays_over_its_row_when_the_order_changes() {
    let mut h = at_w();
    h.click(Hit::Row(4));
    h.press(Key::F(2));
    h.text("draft");
    // Showing hidden files puts .git above everything: each row moves down.
    h.run_command(Command::ToggleHidden);
    let Mode::Rename(rename) = h.app.mode() else { panic!("still naming") };
    assert_eq!((rename.name.as_str(), rename.pos, rename.field.text()), ("b.txt", 5, "draft.txt"));
    h.frame();
    assert_eq!(h.hits.rect_of(Hit::RenameBox).map(|r| r.y), h.hits.rect_of(Hit::Row(5)).map(|r| r.y + 2.0));
    h.press(Key::Enter);
    let (_, request) = the_op(&mut h);
    assert_eq!(request, Request::Rename { path: p("/w/b.txt"), to: "draft.txt".to_string() });
}

#[test]
fn a_name_being_typed_is_given_up_when_its_row_is_no_longer_shown() {
    let mut h = at_w();
    h.run_command(Command::ToggleHidden);
    assert_eq!(h.names()[0], ".git");
    h.click(Hit::Row(0));
    h.press(Key::F(2));
    assert_eq!(rename_text(&h), ".git");
    h.run_command(Command::ToggleHidden);
    assert_eq!(h.app.mode(), &Mode::Browse, "there is no row left to draw the field over");
    assert!(asked(&mut h).is_empty(), "and what was typed is not sent anywhere");
}

#[test]
fn a_folder_read_again_arrives_already_filtered() {
    let mut h = at_w();
    h.key(CTRL, Key::Char('F'));
    h.text("a");
    h.press(Key::Enter);
    assert_eq!(h.names(), v(&["a2.rs", "a10.rs"]));

    // The filter travels with the request, so the rows come back filtered
    // in one step: no frame in between shows the whole folder.
    h.key_no_pump(Mods::NONE, Key::F(5));
    match h.queue.as_slice() {
        [Effect::Load { filter, .. }] => assert_eq!(filter, "a"),
        other => panic!("expected one load, got {other:?}"),
    }
    let loaded = h.perform_next();
    h.deliver(loaded);
    assert!(h.queue.is_empty(), "nothing is left to sort or filter afterwards");
    assert_eq!((h.app.filter(), h.names()), ("a", v(&["a2.rs", "a10.rs"])));

    // Going somewhere else is a different folder, and starts without one.
    h.press(Key::Escape);
    h.key(CTRL, Key::Char('F'));
    h.text("doc");
    h.press(Key::Enter);
    h.click(Hit::Row(0));
    h.key_no_pump(Mods::NONE, Key::Enter);
    match h.queue.as_slice() {
        [Effect::Load { filter, dir, .. }] => assert_eq!((filter.as_str(), dir.as_path()), ("", std::path::Path::new("/w/Docs"))),
        other => panic!("expected one load, got {other:?}"),
    }
}

#[test]
fn a_filter_that_would_hide_a_new_folder_is_not_sent_with_the_reload() {
    let mut h = at_w();
    h.key(CTRL, Key::Char('F'));
    h.text("a");
    h.press(Key::Enter);
    h.run_command(Command::NewFolder);
    let (id, _) = the_op(&mut h);
    w_now(&h, &[Entry::dir("New folder", Some(T0))], &[]);
    h.deliver(Event::OpDone { id, outcome: done(&["/w/New folder"]) });
    match h.queue.as_slice() {
        [Effect::Load { filter, .. }] => assert_eq!(filter, "", "\"New folder\" does not match \"a\""),
        other => panic!("expected one load, got {other:?}"),
    }
    // A name that does match keeps it.
    h.pump();
    h.press(Key::Escape);
    h.key(CTRL, Key::Char('F'));
    h.text("new");
    h.press(Key::Enter);
    h.press(Key::F(2));
    h.text("Newer");
    h.press(Key::Enter);
    let (id, _) = the_op(&mut h);
    h.deliver(Event::OpDone { id, outcome: done(&["/w/Newer"]) });
    match h.queue.as_slice() {
        [Effect::Load { filter, .. }] => assert_eq!(filter, "new"),
        other => panic!("expected one load, got {other:?}"),
    }
}

#[test]
fn everything_a_large_paste_made_is_selected_in_one_pass() {
    // Thousands of names into a folder of thousands: every one is selected,
    // the first has the focus, and nothing else is touched.
    let mut h = at_w();
    h.key(CTRL, Key::Char('V'));
    asked(&mut h);
    let sources: Vec<PathBuf> = (0..3_000).map(|i| p(&format!("/x/new-{i:04}.dat"))).collect();
    h.deliver(Event::ClipboardFiles(Ok(ClipboardFiles { paths: sources, cut: false })));
    let (id, _) = the_op(&mut h);
    let mut extra: Vec<Entry> = (0..3_000).map(|i| Entry::file(&format!("new-{i:04}.dat"), Some(1), Some(T0))).collect();
    extra.extend((0..3_000).map(|i| Entry::file(&format!("old-{i:04}.dat"), Some(1), Some(T0))));
    w_now(&h, &extra, &[]);
    let created: Vec<PathBuf> = (0..3_000).map(|i| p(&format!("/w/new-{i:04}.dat"))).collect();
    h.deliver(Event::OpDone { id, outcome: Outcome { created, ..Outcome::default() } });
    h.pump();
    assert_eq!(h.app.selection().count(), 3_000);
    assert!(h.selected().iter().all(|name| name.starts_with("new-")));
    assert_eq!(h.lead(), Some("new-0000.dat".to_string()));
}

// ---- what the status bar has room for ------------------------------------------------

/// Whether the frame has the line that counts what the folder holds.
fn counts_shown(texts: &[String]) -> bool {
    texts.iter().any(|t| t.contains(" folders \u{00B7} "))
}

#[test]
fn a_message_too_long_for_its_corner_is_given_the_whole_bar() {
    // A short one sits beside the counts, as messages always have.
    let mut h = at_w();
    let id = delete_row(&mut h, 5);
    w_now(&h, &[], &["notes.md"]);
    h.deliver(Event::Trashed { id, result: Ok(Trashed { recycled: 1, stopped_by: None }) });
    h.pump();
    let texts = h.frame();
    assert!(texts.iter().any(|t| t == "Moved notes.md to the Recycle Bin"), "{texts:?}");
    assert!(counts_shown(&texts), "the counts are still there: {texts:?}");

    // A long one would be cut off before it had said what went wrong. It is
    // drawn whole, and the counts give way for as long as it is there.
    let mut h = at_w();
    assert!(counts_shown(&h.frame()));
    let id = delete_row(&mut h, 4);
    let stopped_by = Some(TrashError::NoBin { path: p("/w/b.txt") });
    h.deliver(Event::Trashed { id, result: Ok(Trashed { recycled: 0, stopped_by }) });
    h.pump();
    let said = "Nothing was deleted \u{00B7} b.txt cannot go to the Recycle Bin, and nothing is deleted outright";
    let texts = h.frame();
    assert!(texts.iter().any(|t| t == said), "the message is cut short: {texts:?}");
    assert!(!counts_shown(&texts), "{texts:?}");
    // When it has gone, they are back.
    h.tick(60_000);
    assert!(h.app.status().is_none());
    assert!(counts_shown(&h.frame()));
}

#[test]
fn a_long_name_is_shortened_in_what_is_said_and_whole_in_the_log() {
    let long = "Minutes of the quarterly meeting of the committee, final version (3).docx";
    let mut h = at_w();
    let id = delete_row(&mut h, 4);
    let path = PathBuf::from("/w").join(long);
    let stopped_by = Some(TrashError::NoBin { path: path.clone() });
    h.deliver(Event::Trashed { id, result: Ok(Trashed { recycled: 0, stopped_by }) });
    let (_, text) = status(&h);
    assert_eq!(
        text,
        "Nothing was deleted \u{00B7} Minutes of the quarterly me\u{2026}ion (3).docx cannot go to the Recycle Bin, \
         and nothing is deleted outright"
    );
    // What the name was cut out of is kept where it can be looked up.
    assert!(h.app.log().iter().any(|r| r.kind == "error" && r.detail.ends_with(long)), "the log does not have the whole path");

    // The same for a copy: the status bar names the first failure briefly,
    // and the log has every one of them with its path.
    let (mut h, id) = copying();
    let mut outcome = done(&["/w/a.txt"]);
    outcome.fail(OpError::AccessDenied { path: PathBuf::from("/x/deep/in/a/tree").join(long) });
    outcome.fail(OpError::NotFound { path: p("/x/deep/in/a/tree/other.txt") });
    h.deliver(Event::OpDone { id, outcome });
    let (level, text) = status(&h);
    assert_eq!(level, Level::Error);
    assert_eq!(text, "Copied a.txt \u{00B7} Minutes of the quarterly me\u{2026}ion (3).docx: access denied (and 1 more)");
    let errors: Vec<&str> = h.app.log().iter().filter(|r| r.kind == "error").map(|r| r.detail.as_str()).collect();
    assert_eq!(errors.len(), 2, "{errors:?}");
    assert!(errors[0].starts_with("/x/deep/in/a/tree") && errors[0].ends_with(".docx: access denied"), "{errors:?}");
    assert_eq!(errors[1], "/x/deep/in/a/tree/other.txt: it no longer exists");

    // One item with a long name, asked to be deleted: the name is shortened
    // in the sentence, and nothing about which row it is has changed.
    let mut h = at_w();
    w_now(&h, &[Entry::file(long, Some(1), Some(T0))], &[]);
    h.key(Mods::NONE, Key::F(5));
    let pos = h.names().iter().position(|n| n == long).expect("it is listed");
    let id = delete_row(&mut h, pos);
    assert_eq!(
        h.app.activity().map(|a| a.text.clone()),
        Some("Moving Minutes of the quarterly me\u{2026}ion (3).docx to the Recycle Bin\u{2026}".to_string())
    );
    h.deliver(Event::Trashed { id, result: Ok(Trashed { recycled: 1, stopped_by: None }) });
    assert_eq!(status(&h).1, "Moved Minutes of the quarterly me\u{2026}ion (3).docx to the Recycle Bin");
}

#[test]
fn the_notice_that_something_is_running_goes_when_that_is_no_longer_so() {
    // A second request during a copy is told to wait, or to stop it.
    let (mut h, id) = copying();
    h.click(Hit::Row(4));
    h.press(Key::Delete);
    assert_eq!(status(&h), (Level::Warn, "Wait for the operation in progress to finish, or stop it".to_string()));

    // Stopping it is answered at once. The notice is not left over the
    // answer, still suggesting what has just been done.
    h.frame();
    h.click(Hit::Button(Command::StopOperation));
    assert!(matches!(asked(&mut h).as_slice(), [Effect::StopOp { id: stopped }] if *stopped == id));
    assert!(h.app.status().is_none(), "{:?}", h.app.status());
    let texts = h.frame();
    assert!(texts.iter().any(|t| t == "Stopping\u{2026}"), "{texts:?}");
    assert!(!texts.iter().any(|t| t.starts_with("Wait for")), "{texts:?}");

    // An operation that ends with nothing to say takes the notice with it:
    // "in progress" is not true any more.
    let mut h = at_w();
    h.click(Hit::Row(4));
    h.press(Key::F(2));
    h.text("draft");
    h.press(Key::Enter);
    let (id, _) = the_op(&mut h);
    h.press(Key::Delete);
    assert_eq!(status(&h), (Level::Warn, "Wait for the operation in progress to finish".to_string()));
    w_now(&h, &[Entry::file("draft.txt", Some(300), Some(T0))], &["b.txt"]);
    h.deliver(Event::OpDone { id, outcome: done(&["/w/draft.txt"]) });
    assert!(h.app.status().is_none(), "{:?}", h.app.status());

    // The same when a delete ends, and what it says takes the place.
    let mut h = at_w();
    let id = delete_row(&mut h, 4);
    h.press(Key::F(2));
    assert_eq!(status(&h).1, "Wait for the operation in progress to finish");
    w_now(&h, &[], &["b.txt"]);
    h.deliver(Event::Trashed { id, result: Ok(Trashed { recycled: 1, stopped_by: None }) });
    assert_eq!(status(&h), (Level::Info, "Moved b.txt to the Recycle Bin".to_string()));

    // Any other message is left alone by an operation ending quietly.
    let mut h = at_w();
    h.click(Hit::Row(4));
    h.press(Key::F(2));
    h.text("draft");
    h.press(Key::Enter);
    let (id, _) = the_op(&mut h);
    h.run_command(Command::ToggleHidden);
    let (_, said) = status(&h);
    assert_eq!(said, "Showing hidden files");
    w_now(&h, &[Entry::file("draft.txt", Some(300), Some(T0))], &["b.txt"]);
    h.deliver(Event::OpDone { id, outcome: done(&["/w/draft.txt"]) });
    assert_eq!(status(&h).1, said);
}
