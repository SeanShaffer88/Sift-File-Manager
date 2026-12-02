//! The scanner against a real directory tree, and the workers against scanners
//! that misbehave on purpose.

use sift_core::command::{Command, Motion};
use sift_core::driver::{Backend, Driver, Wake};
use sift_core::entry::{Kind, Listing};
use sift_core::meta::Metadata;
use sift_core::ports::{Cancel, ScanError, Scanner, ShellVerb};
use sift_core::state::{Config, Effect, Event, Load};
use sift_core::view::{ListingData, Sort, SortKey};
use sift_fs::{StdScanner, Workers, MAX_IN_FLIGHT};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

const WAIT: Duration = Duration::from_secs(20);

/// A scratch directory that removes itself.
struct Tree(PathBuf);

impl Tree {
    fn new(tag: &str) -> Tree {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!("sift-fs-{tag}-{}-{n}", std::process::id()));
        // Left over from a run that was killed: start clean.
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create scratch directory");
        Tree(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }

    fn file(&self, rel: &str, bytes: &[u8]) -> PathBuf {
        let p = self.0.join(rel);
        if let Some(parent) = p.parent() {
            fs::create_dir_all(parent).expect("create parent");
        }
        fs::write(&p, bytes).expect("write file");
        p
    }

    fn dir(&self, rel: &str) -> PathBuf {
        let p = self.0.join(rel);
        fs::create_dir_all(&p).expect("create directory");
        p
    }
}

impl Drop for Tree {
    fn drop(&mut self) {
        // Best effort: a leftover scratch directory is not a test failure.
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn scan(dir: &Path) -> Result<Listing, ScanError> {
    StdScanner.scan(dir, &Cancel::new())
}

fn sorted_names(l: &Listing) -> Vec<String> {
    let mut v: Vec<String> = l.entries.iter().map(|e| e.name.clone()).collect();
    v.sort();
    v
}

fn wake_counter() -> (Arc<AtomicUsize>, Wake) {
    let count = Arc::new(AtomicUsize::new(0));
    let c = Arc::clone(&count);
    (count, Arc::new(move || {
        c.fetch_add(1, Ordering::SeqCst);
    }))
}

fn eventually(what: &str, cond: impl Fn() -> bool) {
    let start = Instant::now();
    while !cond() {
        assert!(start.elapsed() < WAIT, "timed out waiting for: {what}");
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn load(generation: u64, dir: &Path) -> Effect {
    Effect::Load {
        generation,
        dir: dir.to_path_buf(),
        meta: Arc::new(Metadata::default()),
        now_ms: 1_796_116_545_509,
        sort: Sort::default(),
        filter: String::new(),
        show_hidden: true,
    }
}

// ---- the scanner ---------------------------------------------------------------

#[test]
fn a_listing_reports_names_kinds_sizes_and_times() {
    let t = Tree::new("basic");
    t.file("notes.md", b"12345");
    t.file("empty.bin", b"");
    t.file("src/main.rs", b"fn main() {}\n");
    t.dir("Photos");

    let l = scan(t.path()).expect("scratch directory lists");
    assert_eq!(l.dir, t.path());
    assert_eq!(l.unreadable, 0);
    assert_eq!(sorted_names(&l), vec!["Photos", "empty.bin", "notes.md", "src"]);

    let by = |name: &str| l.entries.iter().find(|e| e.name == name).expect("entry present");
    assert_eq!((by("notes.md").kind, by("notes.md").size), (Kind::Doc, Some(5)));
    assert_eq!(by("empty.bin").size, Some(0), "an empty file is zero bytes, which is known");
    assert_eq!((by("Photos").kind, by("Photos").size), (Kind::Dir, None), "a folder has no size");
    assert_eq!(by("src").kind, Kind::Dir);
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).expect("clock").as_millis();
    let written = by("notes.md").modified_ms.expect("a fresh file has a modification time");
    let age = i64::try_from(now).expect("fits") - written;
    assert!((-5_000..600_000).contains(&age), "modified {age} ms ago is not plausible");
}

#[test]
fn an_empty_directory_is_an_empty_listing_not_an_error() {
    let t = Tree::new("empty");
    let l = scan(t.path()).expect("lists");
    assert!(l.entries.is_empty());
}

#[test]
fn what_cannot_be_listed_says_which_way_it_failed() {
    let t = Tree::new("errors");
    let file = t.file("a.txt", b"x");

    let missing = t.path().join("no-such-folder");
    assert_eq!(scan(&missing), Err(ScanError::NotFound { path: missing.clone() }));
    assert_eq!(scan(&file), Err(ScanError::NotADirectory { path: file.clone() }));

    let cancelled = Cancel::new();
    cancelled.cancel();
    assert_eq!(StdScanner.scan(t.path(), &cancelled), Err(ScanError::Cancelled));
}

#[cfg(unix)]
#[test]
fn a_folder_without_permission_is_access_denied() {
    use std::os::unix::fs::PermissionsExt;
    let t = Tree::new("denied");
    let locked = t.dir("locked");
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).expect("chmod");
    let result = scan(&locked);
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).expect("chmod back");
    if result.is_ok() {
        // Running as root: permission bits do not apply, so there is nothing to
        // observe. Say so instead of passing silently.
        eprintln!("skipped: this user can read a mode-000 directory");
        return;
    }
    assert_eq!(result, Err(ScanError::AccessDenied { path: locked }));
}

#[cfg(unix)]
#[test]
fn dot_files_are_hidden_and_links_show_what_they_point_at() {
    let t = Tree::new("unix");
    t.file(".env", b"x");
    t.file("plain.txt", b"x");
    let target = t.dir("real");
    std::os::unix::fs::symlink(&target, t.path().join("link-to-dir")).expect("symlink");
    std::os::unix::fs::symlink(t.path().join("gone"), t.path().join("dangling")).expect("symlink");

    let l = scan(t.path()).expect("lists");
    let by = |name: &str| l.entries.iter().find(|e| e.name == name).expect("entry present");
    assert!(by(".env").hidden);
    assert!(!by("plain.txt").hidden);
    assert_eq!(by("link-to-dir").kind, Kind::Dir, "a link to a folder can be entered");
    assert_eq!(by("dangling").kind, Kind::Other, "a broken link is listed, not dropped");
    assert_eq!(l.unreadable, 0);
}

#[cfg(unix)]
#[test]
fn a_name_that_is_not_unicode_can_still_be_opened() {
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;
    let t = Tree::new("bytes");
    let raw = OsString::from_vec(vec![b'f', 0xfe, b'.', b't', b'x', b't']);
    if fs::write(t.path().join(&raw), b"payload").is_err() {
        // Some file systems refuse such names outright; nothing to test there.
        eprintln!("skipped: this file system rejects non-UTF-8 names");
        return;
    }
    let l = scan(t.path()).expect("lists");
    let e = l.entries.first().expect("one entry");
    assert_eq!(e.name, "f\u{fffd}.txt", "shown with a replacement character");
    let read = fs::read(t.path().join(e.os_name())).expect("opened through its exact name");
    assert_eq!(read, b"payload");
}

#[cfg(windows)]
#[test]
fn the_hidden_attribute_marks_an_entry_hidden_and_a_leading_dot_does_not() {
    let t = Tree::new("attrib");
    let secret = t.file("secret.txt", b"x");
    t.file(".dotfile", b"x");
    let status = std::process::Command::new("attrib").arg("+h").arg(&secret).status().expect("run attrib");
    assert!(status.success(), "attrib +h failed");
    let l = scan(t.path()).expect("lists");
    let by = |name: &str| l.entries.iter().find(|e| e.name == name).expect("entry present");
    assert!(by("secret.txt").hidden, "FILE_ATTRIBUTE_HIDDEN is what hides a file on Windows");
    assert!(!by(".dotfile").hidden, "a leading dot means nothing to Explorer");
}

#[cfg(windows)]
#[test]
fn a_drive_root_lists() {
    let root = std::env::var("SystemDrive").map(|d| format!("{d}\\")).unwrap_or_else(|_| "C:\\".to_string());
    let l = scan(Path::new(&root)).expect("the system drive lists");
    assert!(l.entries.iter().any(|e| e.name.eq_ignore_ascii_case("Windows") && e.kind == Kind::Dir));
}

#[test]
fn ten_thousand_entries_scan_completely() {
    let t = Tree::new("many");
    for i in 0..10_000 {
        fs::write(t.path().join(format!("f{i:05}.dat")), b"").expect("write");
    }
    let l = scan(t.path()).expect("lists");
    assert_eq!(l.entries.len(), 10_000);
    assert_eq!(l.unreadable, 0);
}

// ---- the workers ---------------------------------------------------------------

#[test]
fn a_load_runs_off_thread_and_comes_back_as_an_event() {
    let t = Tree::new("worker");
    t.file("b.txt", b"abc");
    t.dir("Sub");
    let (wakes, wake) = wake_counter();
    let mut w = Workers::new(Arc::new(StdScanner), wake);
    assert!(w.submit(load(7, t.path())).is_none(), "a load is taken, not handed back");
    let Some(Event::Loaded { generation, dir, result }) = w.wait(WAIT) else { panic!("no event") };
    assert_eq!((generation, dir.as_path()), (7, t.path()));
    let model = result.expect("the scratch directory lists");
    let names: Vec<&str> = (0..model.len()).filter_map(|i| model.row(i)).map(|r| r.name.as_str()).collect();
    assert_eq!(names, vec!["Sub", "b.txt"], "rows arrive built and ordered");
    eventually("the wake callback", || wakes.load(Ordering::SeqCst) == 1);
    eventually("the scan to be uncounted", || w.in_flight() == 0);
    assert!(w.poll().is_none());
}

#[test]
fn effects_that_need_an_operating_system_are_handed_back() {
    let (_, wake) = wake_counter();
    let mut w = Workers::new(Arc::new(StdScanner), wake);
    for effect in [
        Effect::Shell { verb: ShellVerb::Open, path: PathBuf::from("x") },
        Effect::CopyText("x".into()),
        Effect::ReadClipboard,
        Effect::Quit,
    ] {
        assert_eq!(w.submit(effect.clone()), Some(effect));
    }
    assert!(w.poll().is_none());
}

#[test]
fn a_reorder_runs_off_thread_too() {
    let (_, wake) = wake_counter();
    let mut w = Workers::new(Arc::new(StdScanner), wake);
    let listing = Listing {
        dir: PathBuf::from("/x"),
        entries: vec![
            sift_core::entry::Entry::file("b", Some(1), None),
            sift_core::entry::Entry::file("a", Some(2), None),
        ],
        unreadable: 0,
    };
    let data = Arc::new(ListingData::build(listing, &Metadata::default(), 0));
    let sort = Sort { key: SortKey::Size, asc: false };
    w.submit(Effect::Reorder { generation: 3, data, sort, filter: String::new(), show_hidden: false });
    let Some(Event::Reordered { generation, order, .. }) = w.wait(WAIT) else { panic!("no event") };
    assert_eq!((generation, order), (3, vec![1, 0]), "largest first");
}

struct Bomb;

impl Scanner for Bomb {
    fn scan(&self, _dir: &Path, _cancel: &Cancel) -> Result<Listing, ScanError> {
        panic!("scanner exploded");
    }
}

#[test]
fn a_scanner_that_panics_becomes_an_error_event_and_the_workers_carry_on() {
    let (_, wake) = wake_counter();
    let mut w = Workers::new(Arc::new(Bomb), wake);
    w.submit(load(1, Path::new("/anywhere")));
    let Some(Event::Loaded { generation: 1, result: Err(error), .. }) = w.wait(WAIT) else {
        panic!("a panic must come back as a failed load")
    };
    assert_eq!(
        error,
        ScanError::Panicked { path: PathBuf::from("/anywhere"), message: "scanner exploded".into() }
    );
    eventually("the scan to be uncounted", || w.in_flight() == 0);
    // The next request is served: the panic took nothing else down with it.
    w.submit(load(2, Path::new("/anywhere")));
    assert!(matches!(w.wait(WAIT), Some(Event::Loaded { generation: 2, .. })));
}

/// A scanner that blocks until released: a volume that has stopped answering.
#[derive(Default)]
struct Gate {
    open: Mutex<bool>,
    changed: Condvar,
}

impl Gate {
    fn release(&self) {
        *self.open.lock().expect("gate lock") = true;
        self.changed.notify_all();
    }
}

impl Scanner for Gate {
    fn scan(&self, dir: &Path, _cancel: &Cancel) -> Result<Listing, ScanError> {
        let mut open = self.open.lock().expect("gate lock");
        while !*open {
            open = self.changed.wait(open).expect("gate wait");
        }
        Ok(Listing { dir: dir.to_path_buf(), entries: Vec::new(), unreadable: 0 })
    }
}

#[test]
fn stuck_scans_are_bounded_and_the_overflow_is_refused_not_queued() {
    let gate = Arc::new(Gate::default());
    let (_, wake) = wake_counter();
    let mut w = Workers::new(Arc::clone(&gate) as Arc<dyn Scanner>, wake);
    for g in 0..MAX_IN_FLIGHT {
        w.submit(load(g as u64, Path::new("/dead-share")));
    }
    assert_eq!(w.in_flight(), MAX_IN_FLIGHT);
    assert!(w.poll().is_none(), "all of them are stuck");

    // One more is answered at once, on this thread, with a reason.
    w.submit(load(99, Path::new("/elsewhere")));
    let Some(Event::Loaded { generation: 99, result: Err(error), .. }) = w.poll() else {
        panic!("the overflow request must be refused immediately")
    };
    assert_eq!(error, ScanError::Busy { in_flight: MAX_IN_FLIGHT });

    gate.release();
    for _ in 0..MAX_IN_FLIGHT {
        assert!(matches!(w.wait(WAIT), Some(Event::Loaded { result: Ok(_), .. })));
    }
    eventually("every stuck scan to finish", || w.in_flight() == 0);
}

/// Returns at once for `/fast`; for anything else, waits to be cancelled.
struct Patient;

impl Scanner for Patient {
    fn scan(&self, dir: &Path, cancel: &Cancel) -> Result<Listing, ScanError> {
        if dir == Path::new("/fast") {
            return Ok(Listing { dir: dir.to_path_buf(), entries: Vec::new(), unreadable: 0 });
        }
        let start = Instant::now();
        while !cancel.is_cancelled() {
            if start.elapsed() > WAIT {
                return Err(ScanError::NotFound { path: dir.to_path_buf() });
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        Err(ScanError::Cancelled)
    }
}

#[test]
fn a_newer_load_cancels_the_one_before_it() {
    let (_, wake) = wake_counter();
    let mut w = Workers::new(Arc::new(Patient), wake);
    w.submit(load(1, Path::new("/slow")));
    w.submit(load(2, Path::new("/fast")));
    let mut seen = Vec::new();
    for _ in 0..2 {
        let Some(Event::Loaded { generation, result, .. }) = w.wait(WAIT) else { panic!("no event") };
        seen.push((generation, result.map(|_| ())));
    }
    seen.sort_by_key(|(g, _)| *g);
    assert_eq!(seen, vec![(1, Err(ScanError::Cancelled)), (2, Ok(()))]);
}

// ---- the whole loop: driver, workers and a real disk -------------------------------

/// Pump until the listing in progress has arrived (or failed).
fn settle(d: &mut Driver) {
    let start = Instant::now();
    loop {
        d.pump();
        if !matches!(d.app().load(), Load::Loading { .. }) {
            return;
        }
        assert!(start.elapsed() < WAIT, "timed out waiting for {:?}", d.app().load());
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn row_names(d: &Driver) -> Vec<String> {
    let m = d.app().model();
    (0..m.len()).filter_map(|i| m.row(i)).map(|r| r.name.clone()).collect()
}

#[test]
fn the_application_browses_a_real_directory_through_the_workers() {
    let t = Tree::new("e2e");
    t.file("b.txt", b"abc");
    t.file("Sub/inner.md", b"# inner\n");
    let (_, wake) = wake_counter();
    let workers = Workers::new(Arc::new(StdScanner), wake);
    let mut d = Driver::new(
        Config {
            start: t.path().to_path_buf(),
            places: Vec::new(),
            meta: Metadata::default(),
            now_ms: 1_796_116_545_509,
            size: (1180.0, 720.0),
        },
        vec![Box::new(workers)],
    );
    assert!(matches!(d.app().load(), Load::Loading { .. }), "nothing is read on the calling thread");
    settle(&mut d);
    assert_eq!(d.app().dir(), t.path());
    assert_eq!(row_names(&d), vec!["Sub", "b.txt"]);

    d.run(Command::Move(Motion::Down));
    d.run(Command::Open);
    settle(&mut d);
    assert_eq!(d.app().dir(), t.path().join("Sub"));
    assert_eq!(row_names(&d), vec!["inner.md"]);

    d.run(Command::GoUp);
    settle(&mut d);
    assert_eq!(d.app().dir(), t.path());
    assert_eq!(d.app().selection().lead(), Some(0), "back on the folder that was left");

    // Opening a file is a shell verb. With no platform backend attached it is
    // refused with a reason rather than silently doing nothing.
    d.run(Command::Move(Motion::Down));
    d.run(Command::Open);
    let status = d.app().status().expect("a refusal is shown").text.clone();
    assert!(status.contains("b.txt") && status.contains("no shell backend is attached"), "{status}");
    assert_eq!(d.app().dir(), t.path(), "and the listing is untouched");

    // A folder that vanishes is a typed failure, and the old listing stays.
    fs::remove_dir_all(t.path().join("Sub")).expect("remove");
    d.run(Command::Move(Motion::Up));
    d.run(Command::Open);
    settle(&mut d);
    assert!(matches!(d.app().load(), Load::Failed { error: ScanError::NotFound { .. }, .. }));
    assert_eq!(d.app().dir(), t.path());
    assert_eq!(row_names(&d), vec!["Sub", "b.txt"]);

    // Refreshing afterwards shows what is really there now.
    d.run(Command::Refresh);
    settle(&mut d);
    assert_eq!(row_names(&d), vec!["b.txt"]);
}
