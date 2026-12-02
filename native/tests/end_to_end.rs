//! The application, the backends the window gives it, and a real folder:
//! everything but the window itself.
//!
//! Commands go in the way a key press would send them, the three backends
//! carry them out on their own threads, and what is checked at the end is the
//! disk. Making a folder and renaming run everywhere. The clipboard and the
//! Recycle Bin exist only on Windows, so there the whole round is made with
//! the real ones, and elsewhere what is checked is that the refusal is said
//! and nothing is touched.

#[path = "../src/backends.rs"]
mod backends;

use sift_core::command::{Command, Motion};
use sift_core::driver::{Driver, Wake};
use sift_core::input::{InputEvent, Key, Mods};
use sift_core::meta::Metadata;
use sift_core::state::{App, Config, Level, Load, Mode};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;
use std::time::{Duration, Instant};

const WAIT: Duration = Duration::from_secs(30);

/// A scratch folder that removes itself.
struct Scratch(PathBuf);

impl Scratch {
    fn new(tag: &str) -> Scratch {
        Scratch::in_folder(&std::env::temp_dir(), tag)
    }

    /// A scratch folder somewhere other than the temporary folder: on
    /// another drive, say.
    fn in_folder(parent: &Path, tag: &str) -> Scratch {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, Ordering::SeqCst);
        let dir = parent.join(format!("sift-e2e-{tag}-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create scratch folder");
        Scratch(dir)
    }

    fn at(&self, rel: &str) -> PathBuf {
        self.0.join(rel)
    }

    fn file(&self, rel: &str, text: &str) {
        fs::write(self.at(rel), text).expect("write file");
    }

    fn read(&self, rel: &str) -> String {
        fs::read_to_string(self.at(rel)).unwrap_or_else(|e| panic!("read {rel}: {e}"))
    }

    /// Everything under the folder, as sorted relative paths with `/`,
    /// folders ending in `/`.
    fn listing(&self) -> Vec<String> {
        fn walk(root: &Path, dir: &Path, out: &mut Vec<String>) {
            for entry in fs::read_dir(dir).expect("read scratch folder").flatten() {
                let path = entry.path();
                let rel = path.strip_prefix(root).expect("inside").to_string_lossy().replace('\\', "/");
                if path.is_dir() {
                    out.push(format!("{rel}/"));
                    walk(root, &path, out);
                } else {
                    out.push(rel);
                }
            }
        }
        let mut out = Vec::new();
        walk(&self.0, &self.0, &mut out);
        out.sort();
        out
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// The application with no window: this thread stands in for it, pumping
/// whenever a backend says something is ready.
struct Session {
    driver: Driver,
    woken: Receiver<()>,
}

impl Session {
    fn open(dir: &Path) -> Session {
        let (tx, woken) = channel();
        let wake: Wake = Arc::new(move || {
            // After the session has ended there is nobody to wake.
            let _ = tx.send(());
        });
        let cfg = Config {
            start: dir.to_path_buf(),
            places: Vec::new(),
            meta: Metadata::default(),
            now_ms: 1_796_116_545_509,
            size: (1180.0, 720.0),
        };
        let mut session = Session { driver: Driver::new(cfg, backends::all(wake)), woken };
        session.settle();
        session
    }

    fn app(&self) -> &App {
        self.driver.app()
    }

    fn names(&self) -> Vec<String> {
        let model = self.app().model();
        (0..model.len()).filter_map(|i| model.row(i)).map(|row| row.name.clone()).collect()
    }

    fn status(&self) -> Option<(Level, String)> {
        self.app().status().map(|s| (s.level, s.text.clone()))
    }

    /// Pump until `done` holds, or say what state things were left in.
    fn wait(&mut self, what: &str, done: impl Fn(&App) -> bool) {
        let started = Instant::now();
        loop {
            self.driver.pump();
            if done(self.app()) {
                return;
            }
            assert!(
                started.elapsed() < WAIT,
                "gave up waiting for {what}. Status: {:?}. Rows: {:?}. Mode: {:?}. Operation: {:?}",
                self.status(),
                self.names(),
                self.app().mode(),
                self.app().activity().map(|a| a.text.clone()),
            );
            let _ = self.woken.recv_timeout(Duration::from_millis(20));
        }
    }

    /// Until nothing is being read and no operation is running.
    fn settle(&mut self) {
        self.wait("everything to settle", |app| matches!(app.load(), Load::Idle) && app.activity().is_none());
    }

    fn wait_for_status(&mut self, text: &str) -> Level {
        self.wait(&format!("the status bar to say {text:?}"), |app| app.status().is_some_and(|s| s.text == text));
        self.settle();
        self.app().status().map(|s| s.level).expect("it just said so")
    }

    fn wait_for_row(&mut self, name: &str) {
        self.wait(&format!("{name:?} to be listed"), |app| {
            let model = app.model();
            matches!(app.load(), Load::Idle)
                && app.activity().is_none()
                && (0..model.len()).filter_map(|i| model.row(i)).any(|row| row.name == name)
        });
    }

    fn run(&mut self, command: Command) {
        self.driver.run(command);
    }

    fn key(&mut self, mods: Mods, key: Key) {
        // No frame has been laid out, and a key needs none.
        self.driver.input(&InputEvent::Key { key, mods, repeat: false });
    }

    /// Type a name into the field that is open, replacing all of what is
    /// there, and press Enter.
    fn name_it(&mut self, name: &str) {
        assert!(matches!(self.app().mode(), Mode::Rename(_)), "no name is being edited: {:?}", self.app().mode());
        self.key(Mods::NONE, Key::Home);
        self.key(Mods { shift: true, ..Mods::NONE }, Key::End);
        self.driver.input(&InputEvent::Text(name.to_string()));
        self.key(Mods::NONE, Key::Enter);
    }

    /// Put the selection on the row called `name`, with the keyboard.
    fn select(&mut self, name: &str) {
        let names = self.names();
        let pos = names.iter().position(|n| n == name).unwrap_or_else(|| panic!("{name:?} is not in {names:?}"));
        self.run(Command::Move(Motion::Home));
        for _ in 0..pos {
            self.run(Command::Move(Motion::Down));
        }
        assert_eq!(self.app().selection().lead(), Some(pos));
        assert_eq!(self.app().selection().count(), 1);
    }
}

#[test]
fn a_folder_is_made_named_and_renamed_on_the_disk() {
    let s = Scratch::new("names");
    s.file("a.txt", "alpha");
    fs::create_dir(s.at("sub")).expect("mkdir");
    let mut app = Session::open(&s.0);
    assert_eq!(app.names(), ["sub", "a.txt"]);

    // A new folder appears under its first name, already being renamed.
    app.run(Command::NewFolder);
    app.wait("the new folder to be offered for naming", |a| matches!(a.mode(), Mode::Rename(_)));
    assert_eq!(s.listing(), ["New folder/", "a.txt", "sub/"]);
    app.name_it("made here");
    app.wait_for_row("made here");
    assert_eq!(s.listing(), ["a.txt", "made here/", "sub/"]);
    assert_eq!(app.app().selection().lead().and_then(|i| app.names().get(i).cloned()).as_deref(), Some("made here"));

    // A second one while the first name is free again takes it, and one
    // after that is numbered: nothing is ever made on top of anything.
    app.run(Command::NewFolder);
    app.wait("the second new folder", |a| matches!(a.mode(), Mode::Rename(_)));
    app.key(Mods::NONE, Key::Escape);
    app.run(Command::NewFolder);
    app.wait("the third new folder", |a| matches!(a.mode(), Mode::Rename(_)));
    app.key(Mods::NONE, Key::Escape);
    assert_eq!(s.listing(), ["New folder (2)/", "New folder/", "a.txt", "made here/", "sub/"]);

    // Renaming a file: only the part before the extension is selected, so
    // typing over it keeps `.txt`.
    app.settle();
    app.select("a.txt");
    app.run(Command::Rename);
    assert!(matches!(app.app().mode(), Mode::Rename(_)));
    app.driver.input(&InputEvent::Text("renamed".to_string()));
    app.key(Mods::NONE, Key::Enter);
    app.wait_for_row("renamed.txt");
    assert_eq!(s.read("renamed.txt"), "alpha");
    assert!(!s.at("a.txt").exists());

    // Onto a name that is taken: refused, and both are as they were.
    app.select("renamed.txt");
    app.run(Command::Rename);
    app.name_it("sub");
    assert_eq!(app.wait_for_status("Could not rename: that name is already taken"), Level::Error);
    assert_eq!(s.read("renamed.txt"), "alpha");
    assert!(s.at("sub").is_dir());

    // A name the system would not keep as typed never leaves the field.
    app.select("renamed.txt");
    app.run(Command::Rename);
    app.name_it("a/b");
    assert!(matches!(app.app().mode(), Mode::Rename(_)), "the field stays open on a name that cannot be used");
    app.key(Mods::NONE, Key::Escape);
    assert_eq!(s.listing(), ["New folder (2)/", "New folder/", "made here/", "renamed.txt", "sub/"]);
}

#[cfg(not(windows))]
#[test]
fn off_windows_the_clipboard_and_the_recycle_bin_are_refused_and_nothing_is_touched() {
    let s = Scratch::new("refused");
    s.file("a.txt", "alpha");
    let mut app = Session::open(&s.0);
    app.select("a.txt");

    app.run(Command::Delete);
    let said = app.wait_for_status("Could not delete: the Recycle Bin is only available on Windows");
    assert_eq!(said, Level::Error);
    // There is no other way of deleting in Sift, so it is still there.
    assert_eq!(s.read("a.txt"), "alpha");
    assert_eq!(app.names(), ["a.txt"]);

    app.run(Command::Copy);
    app.wait_for_status("Could not put that on the clipboard: the clipboard is only available on Windows");
    app.run(Command::Paste);
    app.wait_for_status("Paste failed: the clipboard is only available on Windows");
    assert_eq!(s.listing(), ["a.txt"]);
}

/// There is one clipboard, and tests run side by side. Each test that uses
/// the real one holds this for as long as it does.
#[cfg(windows)]
fn the_clipboard() -> std::sync::MutexGuard<'static, ()> {
    static THE_CLIPBOARD: std::sync::Mutex<()> = std::sync::Mutex::new(());
    // A test that failed while holding it has not broken the clipboard.
    THE_CLIPBOARD.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The whole round with the real clipboard and the real Recycle Bin. It puts
/// one small file, `a.txt`, in the Recycle Bin of whoever runs it.
#[cfg(windows)]
#[test]
fn files_are_copied_moved_and_recycled_through_the_real_clipboard_and_bin() {
    use sift_platform::{Native, System};

    let _alone = the_clipboard();
    let s = Scratch::new("round");
    s.file("a.txt", "alpha");
    fs::create_dir(s.at("sub")).expect("mkdir");
    let mut app = Session::open(&s.0);

    // Copy, and paste beside the original: a copy, under a name of its own.
    app.select("a.txt");
    app.run(Command::Copy);
    assert_eq!(app.wait_for_status("1 item copied. Paste with Ctrl+V."), Level::Info);
    let on_clipboard = Native.clipboard_get_files().expect("read the clipboard");
    assert_eq!((on_clipboard.paths, on_clipboard.cut), (vec![s.at("a.txt")], false));
    app.run(Command::Paste);
    app.wait_for_row("a - Copy.txt");
    assert_eq!(s.listing(), ["a - Copy.txt", "a.txt", "sub/"]);
    assert_eq!(s.read("a - Copy.txt"), "alpha");
    assert_eq!(s.read("a.txt"), "alpha", "the original is untouched");
    // A copy stays on the clipboard, to be pasted again.
    assert_eq!(Native.clipboard_get_files().map(|f| f.paths.len()), Ok(1));

    // Cut, go into the folder, paste: a move. Afterwards the clipboard has
    // let go of it, because it is no longer where the clipboard said.
    app.select("a - Copy.txt");
    app.run(Command::Cut);
    assert_eq!(app.wait_for_status("1 item cut. Paste with Ctrl+V."), Level::Info);
    assert_eq!(Native.clipboard_get_files().map(|f| f.cut), Ok(true));
    app.select("sub");
    app.run(Command::Open);
    let sub = s.at("sub");
    app.wait("the folder to open", |a| a.dir() == sub && matches!(a.load(), Load::Idle));
    app.run(Command::Paste);
    app.wait_for_row("a - Copy.txt");
    assert_eq!(s.listing(), ["a.txt", "sub/", "sub/a - Copy.txt"]);
    assert_eq!(s.read("sub/a - Copy.txt"), "alpha");
    let started = Instant::now();
    while Native.clipboard_get_files().map(|f| f.paths.len()) != Ok(0) {
        assert!(started.elapsed() < WAIT, "the clipboard still lists what was moved");
        app.driver.pump();
        std::thread::sleep(Duration::from_millis(10));
    }

    // Pasting it again in the same place does nothing, and says so.
    app.run(Command::Paste);
    assert_eq!(app.wait_for_status("Nothing to paste: the clipboard holds no files"), Level::Info);

    // Delete: to the Recycle Bin, and off the list.
    app.run(Command::GoUp);
    let top = s.0.clone();
    app.wait("the folder above to open", |a| a.dir() == top && matches!(a.load(), Load::Idle));
    app.select("a.txt");
    app.run(Command::Delete);
    assert_eq!(app.wait_for_status("Moved a.txt to the Recycle Bin"), Level::Info);
    assert_eq!(s.listing(), ["sub/", "sub/a - Copy.txt"]);
    assert_eq!(app.names(), ["sub"]);
}

/// A folder on a drive other than the one the temporary folder is on.
/// GitHub's Windows machines have one, and say where in `RUNNER_TEMP`; most
/// other machines do not.
#[cfg(windows)]
fn another_drive() -> Option<PathBuf> {
    use std::path::Component;
    let here = std::env::temp_dir();
    let Some(Component::Prefix(home)) = here.components().next() else { return None };
    let there = PathBuf::from(std::env::var_os("RUNNER_TEMP")?);
    let Some(Component::Prefix(other)) = there.components().next() else { return None };
    let same = home.as_os_str().to_string_lossy().eq_ignore_ascii_case(&other.as_os_str().to_string_lossy());
    (!same && there.is_dir()).then_some(there)
}

/// A move between two real drives, from one window to another. It is the one
/// operation that takes originals away after copying them, so it is the one
/// that could lose something: Windows refuses the rename, Sift copies, checks
/// each copy, and only then removes.
#[cfg(windows)]
#[test]
fn a_move_to_another_drive_arrives_whole_and_only_then_leaves() {
    use sift_platform::{Native, System};

    let Some(elsewhere) = another_drive() else {
        // One drive is not a pass, only an absence; on a build machine it is
        // said by failing.
        assert!(std::env::var_os("CI").is_none(), "no second drive was found through RUNNER_TEMP, so this did not run");
        eprintln!("SKIPPED: there is no second drive to move to");
        return;
    };
    let _alone = the_clipboard();
    let near = Scratch::new("near");
    let far = Scratch::in_folder(&elsewhere, "far");
    near.file("a.txt", "alpha");
    fs::create_dir_all(near.at("album/inner")).expect("mkdir");
    near.file("album/one.txt", "1");
    near.file("album/inner/two.txt", "22");
    near.file("stays.txt", "not asked for");
    // The name is taken where it is going. Nothing is replaced.
    far.file("a.txt", "already here");
    let written = fs::metadata(near.at("a.txt")).and_then(|m| m.modified()).expect("the modified time");

    // Cut the folder and the file in one window.
    let mut from = Session::open(&near.0);
    assert_eq!(from.names(), ["album", "a.txt", "stays.txt"]);
    from.select("album");
    from.key(Mods { shift: true, ..Mods::NONE }, Key::Down);
    from.run(Command::Cut);
    assert_eq!(from.wait_for_status("2 items cut. Paste with Ctrl+V."), Level::Info);

    // Paste them in another, which is looking at the other drive.
    let mut to = Session::open(&far.0);
    to.run(Command::Paste);
    to.wait_for_row("album");
    assert_eq!(to.status(), Some((Level::Info, "Moved 2 items \u{00B7} 1 renamed to keep both".to_string())));

    // Everything arrived, under a name of its own where the name was taken.
    assert_eq!(
        far.listing(),
        ["a (2).txt", "a.txt", "album/", "album/inner/", "album/inner/two.txt", "album/one.txt"]
    );
    assert_eq!(far.read("a.txt"), "already here", "what was there is as it was");
    assert_eq!(far.read("a (2).txt"), "alpha");
    assert_eq!(far.read("album/one.txt"), "1");
    assert_eq!(far.read("album/inner/two.txt"), "22");
    // With the time it was last written, to within what any file system keeps.
    let arrived = fs::metadata(far.at("a (2).txt")).and_then(|m| m.modified()).expect("the modified time");
    let apart = arrived.duration_since(written).or_else(|_| written.duration_since(arrived)).expect("two times");
    assert!(apart <= Duration::from_secs(2), "the copy's modified time is {apart:?} from the original's");

    // And only what was moved has left.
    assert_eq!(near.listing(), ["stays.txt"]);
    assert_eq!(near.read("stays.txt"), "not asked for");

    // The clipboard lets go of what is no longer where it said.
    let started = Instant::now();
    while Native.clipboard_get_files().map(|f| f.paths.len()) != Ok(0) {
        assert!(started.elapsed() < WAIT, "the clipboard still lists what was moved");
        to.driver.pump();
        std::thread::sleep(Duration::from_millis(10));
    }
}
