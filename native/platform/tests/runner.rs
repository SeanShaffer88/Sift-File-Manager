//! The platform runner: one thread per request, every request answered once.
//!
//! Most of this runs anywhere, against a stand-in system that can be made to
//! hang, fail or panic. The tests at the end put the real one through the calls
//! that are safe to make unattended.

use sift_core::command::{Command, Motion};
use sift_core::driver::{Backend, Driver, Wake};
use sift_core::effects::perform;
use sift_core::entry::{Entry, Listing};
use sift_core::meta::Metadata;
use sift_core::ops::Request;
use sift_core::ports::{
    Cancel, ClipboardError, ClipboardFiles, ScanError, Scanner, ShellError, ShellVerb, TrashError, Trashed,
};
use sift_core::state::{Config, Effect, Event, Level, Load};
use sift_core::view::{ListingData, Sort};
use sift_platform::{Platform, System, MAX_IN_FLIGHT};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const WAIT: Duration = Duration::from_secs(20);
/// Long enough to notice an answer that should not have come.
const BRIEFLY: Duration = Duration::from_millis(150);

fn wake_counter() -> (Arc<AtomicUsize>, Wake) {
    let count = Arc::new(AtomicUsize::new(0));
    let c = Arc::clone(&count);
    (count, Arc::new(move || {
        c.fetch_add(1, Ordering::SeqCst);
    }))
}

/// Wait for exactly `expected` wakes.
///
/// A worker queues its answer and then wakes the window — in that order, so the
/// window never wakes to find nothing. A test that has just read the answer can
/// therefore be a moment ahead of the wake, and must wait for it, not assume it.
fn expect_wakes(count: &AtomicUsize, expected: usize) {
    let start = Instant::now();
    while count.load(Ordering::SeqCst) < expected {
        assert!(
            start.elapsed() < WAIT,
            "{} of {expected} wakes after {:?}",
            count.load(Ordering::SeqCst),
            start.elapsed()
        );
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(count.load(Ordering::SeqCst), expected, "more wakes than answers");
}

fn open(path: &str) -> Effect {
    Effect::Shell { verb: ShellVerb::Open, path: PathBuf::from(path) }
}

// ---- a system that does what it is told -------------------------------------------

/// Records every call. A path containing "hang" blocks until released; one
/// containing "panic" panics; one containing "denied" is refused.
struct Scripted {
    calls: Mutex<Vec<String>>,
    clipboard: Mutex<String>,
    /// The clipboard's other side: a list of files, when it holds one.
    files: Mutex<ClipboardFiles>,
    /// Signalled once by each call that starts to hang.
    hanging: Mutex<Sender<()>>,
    /// Each hanging call waits for one message here.
    release: Mutex<Receiver<()>>,
}

struct Controls {
    system: Arc<Scripted>,
    hanging: Receiver<()>,
    release: Sender<()>,
}

fn scripted() -> Controls {
    let (hanging_tx, hanging_rx) = channel();
    let (release_tx, release_rx) = channel();
    let system = Arc::new(Scripted {
        calls: Mutex::new(Vec::new()),
        clipboard: Mutex::new("what was on the clipboard".to_string()),
        files: Mutex::new(ClipboardFiles::default()),
        hanging: Mutex::new(hanging_tx),
        release: Mutex::new(release_rx),
    });
    Controls { system, hanging: hanging_rx, release: release_tx }
}

impl Scripted {
    fn calls(&self) -> Vec<String> {
        self.calls.lock().expect("calls lock").clone()
    }

    fn note(&self, call: String) {
        self.calls.lock().expect("calls lock").push(call);
    }
}

impl System for Scripted {
    fn shell(&self, verb: ShellVerb, path: &Path) -> Result<(), ShellError> {
        let text = path.to_string_lossy().into_owned();
        self.note(format!("{} {text}", verb.label()));
        if text.contains("hang") {
            self.hanging.lock().expect("hanging lock").send(()).expect("the test is listening");
            // One call at a time waits for its release; the lock is held while
            // waiting, which queues the others behind it. That is fine here: all
            // that matters is that each one stays blocked until told otherwise.
            self.release.lock().expect("release lock").recv().expect("the test releases every call");
        }
        if text.contains("panic") {
            panic!("the shell stand-in was asked to panic on {text}");
        }
        if text.contains("denied") {
            return Err(ShellError::AccessDenied);
        }
        Ok(())
    }

    fn clipboard_set(&self, text: &str) -> Result<(), ClipboardError> {
        self.note(format!("copy {text}"));
        if text.contains("panic") {
            panic!("the clipboard stand-in was asked to panic");
        }
        *self.clipboard.lock().expect("clipboard lock") = text.to_string();
        Ok(())
    }

    fn clipboard_get(&self) -> Result<String, ClipboardError> {
        self.note("paste".to_string());
        Ok(self.clipboard.lock().expect("clipboard lock").clone())
    }

    fn trash(&self, paths: &[PathBuf]) -> Result<Trashed, TrashError> {
        let names: Vec<String> = paths.iter().map(|p| p.to_string_lossy().into_owned()).collect();
        self.note(format!("trash {}", names.join(" ")));
        if names.iter().any(|n| n.contains("hang")) {
            self.hanging.lock().expect("hanging lock").send(()).expect("the test is listening");
            self.release.lock().expect("release lock").recv().expect("the test releases every call");
        }
        if names.iter().any(|n| n.contains("panic")) {
            panic!("the Recycle Bin stand-in was asked to panic");
        }
        if let Some(path) = paths.iter().find(|p| p.to_string_lossy().contains("relative")) {
            return Err(TrashError::UnsafePath { path: path.clone() });
        }
        // One it cannot move: the rest go, and that one is named.
        match paths.iter().find(|p| p.to_string_lossy().contains("denied")) {
            Some(path) => Ok(Trashed {
                recycled: paths.len() - 1,
                stopped_by: Some(TrashError::Item { path: path.clone(), code: ACCESS_DENIED }),
            }),
            None => Ok(Trashed { recycled: paths.len(), stopped_by: None }),
        }
    }

    fn clipboard_set_files(&self, paths: &[PathBuf], cut: bool) -> Result<(), ClipboardError> {
        self.note(format!("{} {} files", if cut { "cut" } else { "copy" }, paths.len()));
        if paths.iter().any(|p| p.to_string_lossy().contains("panic")) {
            panic!("the clipboard stand-in was asked to panic");
        }
        *self.files.lock().expect("files lock") = ClipboardFiles { paths: paths.to_vec(), cut };
        Ok(())
    }

    fn clipboard_get_files(&self) -> Result<ClipboardFiles, ClipboardError> {
        self.note("paste files".to_string());
        Ok(self.files.lock().expect("files lock").clone())
    }

    fn clipboard_forget(&self, paths: &[PathBuf]) -> Result<(), ClipboardError> {
        self.note(format!("forget {} files", paths.len()));
        let mut held = self.files.lock().expect("files lock");
        if held.cut && held.paths == paths {
            *held = ClipboardFiles::default();
        }
        Ok(())
    }
}

/// `E_ACCESSDENIED`, as the shell reports it for one item.
const ACCESS_DENIED: i32 = i32::from_ne_bytes(0x8007_0005u32.to_ne_bytes());

fn runner(controls: &Controls) -> (Platform, Arc<AtomicUsize>) {
    let (wakes, wake) = wake_counter();
    (Platform::with_system(Arc::clone(&controls.system) as Arc<dyn System>, wake), wakes)
}

fn next(p: &mut Platform) -> Event {
    p.wait(WAIT).expect("an answer within the time limit")
}

// ---- which effects it takes -------------------------------------------------------

#[test]
fn effects_it_does_not_perform_are_handed_back_untouched() {
    let controls = scripted();
    let (mut p, wakes) = runner(&controls);
    let data = Arc::new(ListingData::build(
        Listing { dir: PathBuf::from("/w"), entries: Vec::new(), unreadable: 0 },
        &Metadata::default(),
        0,
    ));
    let others = [
        Effect::Quit,
        Effect::Load {
            generation: 7,
            dir: PathBuf::from("/w"),
            meta: Arc::new(Metadata::default()),
            now_ms: 0,
            sort: Sort::default(),
            filter: String::new(),
            show_hidden: false,
        },
        Effect::Reorder { generation: 8, data, sort: Sort::default(), filter: String::new(), show_hidden: false },
        // Copying and moving are the file-system side's work. Only deleting
        // comes here, because only the system can reach the Recycle Bin.
        Effect::FileOp { id: 9, request: Request::NewFolder { dir: PathBuf::from("/w"), name: "New folder".to_string() } },
        Effect::StopOp { id: 9 },
    ];
    for effect in others {
        let before = effect.clone();
        assert_eq!(p.submit(effect), Some(before));
    }
    assert!(p.wait(BRIEFLY).is_none(), "nothing was started, so nothing is answered");
    assert_eq!(wakes.load(Ordering::SeqCst), 0);
    assert!(controls.system.calls().is_empty());
    assert_eq!(p.name(), "shell");
}

#[test]
fn each_request_is_answered_with_its_own_kind_of_event_and_wakes_the_window() {
    let controls = scripted();
    let (mut p, wakes) = runner(&controls);

    assert_eq!(p.submit(open("/w/notes.md")), None);
    assert_eq!(next(&mut p), Event::ShellDone { verb: ShellVerb::Open, path: PathBuf::from("/w/notes.md"), result: Ok(()) });

    assert_eq!(p.submit(Effect::Shell { verb: ShellVerb::Reveal, path: PathBuf::from("/w/denied.txt") }), None);
    assert_eq!(
        next(&mut p),
        Event::ShellDone {
            verb: ShellVerb::Reveal,
            path: PathBuf::from("/w/denied.txt"),
            result: Err(ShellError::AccessDenied),
        }
    );

    assert_eq!(p.submit(Effect::CopyText("C:\\Users\\sean".to_string())), None);
    assert_eq!(next(&mut p), Event::Copied(Ok(())));

    assert_eq!(p.submit(Effect::ReadClipboard), None);
    assert_eq!(next(&mut p), Event::Clipboard(Ok("C:\\Users\\sean".to_string())));

    assert_eq!(
        controls.system.calls(),
        vec!["open /w/notes.md", "show in Explorer /w/denied.txt", "copy C:\\Users\\sean", "paste"]
    );
    expect_wakes(&wakes, 4); // one per answer
    assert_eq!(p.in_flight(), 0);
    assert!(p.poll().is_none());
}

#[test]
fn deleting_and_the_clipboard_s_files_are_answered_each_with_their_own_event() {
    let controls = scripted();
    let (mut p, wakes) = runner(&controls);
    let (a, b) = (PathBuf::from("/w/a.txt"), PathBuf::from("/w/b"));

    // To the Recycle Bin, under the number the application gave it.
    assert_eq!(p.submit(Effect::Trash { id: 41, paths: vec![a.clone(), b.clone()] }), None);
    assert_eq!(next(&mut p), Event::Trashed { id: 41, result: Ok(Trashed { recycled: 2, stopped_by: None }) });

    // One that could not go is named, and the count is of those that did.
    let denied = PathBuf::from("/w/denied.txt");
    assert_eq!(p.submit(Effect::Trash { id: 42, paths: vec![a.clone(), denied.clone()] }), None);
    let stopped_by = Some(TrashError::Item { path: denied, code: ACCESS_DENIED });
    assert_eq!(next(&mut p), Event::Trashed { id: 42, result: Ok(Trashed { recycled: 1, stopped_by }) });

    // One that is refused before the system is asked.
    let relative = PathBuf::from("relative/name.txt");
    assert_eq!(p.submit(Effect::Trash { id: 43, paths: vec![relative.clone()] }), None);
    assert_eq!(next(&mut p), Event::Trashed { id: 43, result: Err(TrashError::UnsafePath { path: relative }) });

    // Files copied, then read back by a paste.
    assert_eq!(p.submit(Effect::CopyFiles { paths: vec![a.clone(), b.clone()], cut: false }), None);
    assert_eq!(next(&mut p), Event::FilesCopied { count: 2, cut: false, result: Ok(()) });
    assert_eq!(p.submit(Effect::ReadClipboardFiles), None);
    let copied = ClipboardFiles { paths: vec![a.clone(), b.clone()], cut: false };
    assert_eq!(next(&mut p), Event::ClipboardFiles(Ok(copied.clone())));

    // Forgetting is for what was cut. A copy stays on the clipboard.
    assert_eq!(p.submit(Effect::ForgetCut { paths: vec![a.clone(), b.clone()] }), None);
    assert_eq!(next(&mut p), Event::CutForgotten(Ok(())));
    p.submit(Effect::ReadClipboardFiles);
    assert_eq!(next(&mut p), Event::ClipboardFiles(Ok(copied)));

    // Cut, pasted, and then let go of: the clipboard is empty afterwards.
    p.submit(Effect::CopyFiles { paths: vec![a.clone()], cut: true });
    assert_eq!(next(&mut p), Event::FilesCopied { count: 1, cut: true, result: Ok(()) });
    p.submit(Effect::ReadClipboardFiles);
    assert_eq!(next(&mut p), Event::ClipboardFiles(Ok(ClipboardFiles { paths: vec![a.clone()], cut: true })));
    // Not if it is asked to forget something other than what is there.
    p.submit(Effect::ForgetCut { paths: vec![b] });
    assert_eq!(next(&mut p), Event::CutForgotten(Ok(())));
    p.submit(Effect::ReadClipboardFiles);
    assert_eq!(next(&mut p), Event::ClipboardFiles(Ok(ClipboardFiles { paths: vec![a.clone()], cut: true })));
    p.submit(Effect::ForgetCut { paths: vec![a] });
    assert_eq!(next(&mut p), Event::CutForgotten(Ok(())));
    p.submit(Effect::ReadClipboardFiles);
    assert_eq!(next(&mut p), Event::ClipboardFiles(Ok(ClipboardFiles::default())));

    assert_eq!(
        controls.system.calls(),
        vec![
            "trash /w/a.txt /w/b",
            "trash /w/a.txt /w/denied.txt",
            "trash relative/name.txt",
            "copy 2 files",
            "paste files",
            "forget 2 files",
            "paste files",
            "cut 1 files",
            "paste files",
            "forget 1 files",
            "paste files",
            "forget 1 files",
            "paste files",
        ]
    );
    expect_wakes(&wakes, 13);
    assert_eq!(p.in_flight(), 0);
}

// ---- failure is contained ---------------------------------------------------------

#[test]
fn a_call_that_hangs_holds_up_nothing_else() {
    let controls = scripted();
    let (mut p, _) = runner(&controls);

    p.submit(open("//dead-server/share/hang.docx"));
    controls.hanging.recv_timeout(WAIT).expect("the call started and is now stuck");
    assert_eq!(p.in_flight(), 1);

    // Other work goes straight through while that one sits there.
    p.submit(Effect::ReadClipboard);
    assert_eq!(next(&mut p), Event::Clipboard(Ok("what was on the clipboard".to_string())));
    p.submit(open("/w/fine.txt"));
    assert_eq!(next(&mut p), Event::ShellDone { verb: ShellVerb::Open, path: PathBuf::from("/w/fine.txt"), result: Ok(()) });
    assert!(p.wait(BRIEFLY).is_none(), "the stuck call has still not answered");
    assert_eq!(p.in_flight(), 1);

    // When the network finally gives up, its answer arrives like any other.
    controls.release.send(()).expect("the call is waiting");
    assert!(matches!(next(&mut p), Event::ShellDone { path, result: Ok(()), .. } if path.ends_with("hang.docx")));
    assert_eq!(p.in_flight(), 0);
}

#[test]
fn past_the_limit_new_requests_are_refused_rather_than_piled_up() {
    let controls = scripted();
    let (mut p, wakes) = runner(&controls);

    for i in 0..MAX_IN_FLIGHT {
        p.submit(open(&format!("//dead-server/hang-{i}")));
    }
    for _ in 0..MAX_IN_FLIGHT {
        controls.hanging.recv_timeout(WAIT).expect("every call started");
    }
    assert_eq!(p.in_flight(), MAX_IN_FLIGHT);
    assert_eq!(wakes.load(Ordering::SeqCst), 0);

    // The next of each kind is refused at once, each with its own typed reason.
    let refused = Instant::now();
    p.submit(open("/w/one-too-many.txt"));
    assert_eq!(
        next(&mut p),
        Event::ShellDone {
            verb: ShellVerb::Open,
            path: PathBuf::from("/w/one-too-many.txt"),
            result: Err(ShellError::Overloaded { in_flight: MAX_IN_FLIGHT }),
        }
    );
    p.submit(Effect::CopyText("x".to_string()));
    assert_eq!(next(&mut p), Event::Copied(Err(ClipboardError::Overloaded { in_flight: MAX_IN_FLIGHT })));
    p.submit(Effect::ReadClipboard);
    assert_eq!(next(&mut p), Event::Clipboard(Err(ClipboardError::Overloaded { in_flight: MAX_IN_FLIGHT })));
    let overloaded = ClipboardError::Overloaded { in_flight: MAX_IN_FLIGHT };
    p.submit(Effect::Trash { id: 5, paths: vec![PathBuf::from("/w/one-too-many.txt")] });
    assert_eq!(next(&mut p), Event::Trashed { id: 5, result: Err(TrashError::Overloaded { in_flight: MAX_IN_FLIGHT }) });
    p.submit(Effect::CopyFiles { paths: vec![PathBuf::from("/w/one-too-many.txt")], cut: true });
    assert_eq!(next(&mut p), Event::FilesCopied { count: 1, cut: true, result: Err(overloaded.clone()) });
    p.submit(Effect::ReadClipboardFiles);
    assert_eq!(next(&mut p), Event::ClipboardFiles(Err(overloaded.clone())));
    p.submit(Effect::ForgetCut { paths: Vec::new() });
    assert_eq!(next(&mut p), Event::CutForgotten(Err(overloaded)));
    assert!(refused.elapsed() < Duration::from_secs(5), "a refusal does not wait for anything");
    assert_eq!(p.in_flight(), MAX_IN_FLIGHT, "and no thread was added for them");
    assert!(!controls.system.calls().iter().any(|c| c.contains("one-too-many")), "the system was never asked");
    expect_wakes(&wakes, 7); // refusals wake the window too

    // Once the stuck ones finish, the runner takes work again.
    for _ in 0..MAX_IN_FLIGHT {
        controls.release.send(()).expect("a call is waiting");
    }
    for _ in 0..MAX_IN_FLIGHT {
        assert!(matches!(next(&mut p), Event::ShellDone { result: Ok(()), .. }));
    }
    assert_eq!(p.in_flight(), 0);
    p.submit(open("/w/afterwards.txt"));
    assert!(matches!(next(&mut p), Event::ShellDone { result: Ok(()), .. }));
}

#[test]
fn a_panic_inside_a_system_call_is_reported_not_swallowed() {
    let controls = scripted();
    let (mut p, wakes) = runner(&controls);

    p.submit(open("/w/panic.txt"));
    match next(&mut p) {
        Event::ShellDone { verb: ShellVerb::Open, path, result: Err(ShellError::Panicked { message }) } => {
            assert_eq!(path, PathBuf::from("/w/panic.txt"));
            assert!(message.contains("asked to panic on /w/panic.txt"), "{message}");
        }
        other => panic!("expected a reported panic, got {other:?}"),
    }
    p.submit(Effect::CopyText("panic".to_string()));
    match next(&mut p) {
        Event::Copied(Err(ClipboardError::Panicked { message })) => {
            assert!(message.contains("asked to panic"), "{message}");
        }
        other => panic!("expected a reported panic, got {other:?}"),
    }

    // A delete that falls over says so under its own number. How far it got
    // is not known, which is why this is the failure the application answers
    // by looking at the folder again.
    p.submit(Effect::Trash { id: 77, paths: vec![PathBuf::from("/w/panic.txt")] });
    match next(&mut p) {
        Event::Trashed { id: 77, result: Err(TrashError::Panicked { message }) } => {
            assert!(message.contains("asked to panic"), "{message}");
        }
        other => panic!("expected a reported panic, got {other:?}"),
    }
    p.submit(Effect::CopyFiles { paths: vec![PathBuf::from("/w/panic.txt")], cut: false });
    match next(&mut p) {
        Event::FilesCopied { count: 1, cut: false, result: Err(ClipboardError::Panicked { message }) } => {
            assert!(message.contains("asked to panic"), "{message}");
        }
        other => panic!("expected a reported panic, got {other:?}"),
    }

    assert_eq!(p.in_flight(), 0, "a panicking call still gives its slot back");
    expect_wakes(&wakes, 4);
    // And the runner is none the worse for it.
    p.submit(Effect::ReadClipboard);
    assert_eq!(next(&mut p), Event::Clipboard(Ok("what was on the clipboard".to_string())));
}

#[test]
fn dropping_the_runner_with_a_call_in_progress_is_harmless() {
    let controls = scripted();
    let (mut p, wakes) = runner(&controls);
    p.submit(open("/w/hang.txt"));
    controls.hanging.recv_timeout(WAIT).expect("the call started");
    drop(p);
    // The thread finishes into a closed channel: no panic, and no wake for an
    // answer nobody can collect.
    controls.release.send(()).expect("the call is waiting");
    std::thread::sleep(BRIEFLY);
    assert_eq!(wakes.load(Ordering::SeqCst), 0);
}

// ---- as a backend of the driver ---------------------------------------------------------

struct OneFolder;

impl Scanner for OneFolder {
    fn scan(&self, dir: &Path, _cancel: &Cancel) -> Result<Listing, ScanError> {
        if dir == Path::new("/w") {
            let entries = vec![Entry::file("notes.md", Some(10), None), Entry::file("denied.txt", Some(10), None)];
            Ok(Listing { dir: dir.to_path_buf(), entries, unreadable: 0 })
        } else {
            Err(ScanError::NotFound { path: dir.to_path_buf() })
        }
    }
}

/// Lists inline, so the test has only the platform's threads to wait for.
struct Lister(VecDeque<Event>);

impl Backend for Lister {
    fn name(&self) -> &'static str {
        "lister"
    }

    fn submit(&mut self, effect: Effect) -> Option<Effect> {
        match perform(effect, &OneFolder, &Cancel::new()) {
            Ok(event) => {
                self.0.push_back(event);
                None
            }
            Err(other) => Some(other),
        }
    }

    fn poll(&mut self) -> Option<Event> {
        self.0.pop_front()
    }
}

/// Pump until the status bar says something, or give up.
fn status_after(d: &mut Driver, wakes: &AtomicUsize, at_least: usize) -> (Level, String) {
    let start = Instant::now();
    loop {
        // Only pump once the runner has signalled: this is what the window does.
        if wakes.load(Ordering::SeqCst) >= at_least {
            d.pump();
            if let Some(status) = d.app().status() {
                return (status.level, status.text.clone());
            }
        }
        assert!(start.elapsed() < WAIT, "no status after {:?}", start.elapsed());
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn the_application_reaches_the_system_through_the_driver() {
    let controls = scripted();
    let (wakes, wake) = wake_counter();
    let platform = Platform::with_system(Arc::clone(&controls.system) as Arc<dyn System>, wake);
    let mut d = Driver::new(
        Config {
            start: PathBuf::from("/w"),
            places: Vec::new(),
            meta: Metadata::default(),
            now_ms: 1_796_116_545_509,
            size: (1180.0, 720.0),
        },
        vec![Box::new(Lister(VecDeque::new())), Box::new(platform)],
    );
    d.pump();
    assert!(matches!(d.app().load(), Load::Idle));

    // Copy the folder's path: the text reaches the system, and the answer comes
    // back as the confirmation the user sees.
    d.run(Command::CopyPath);
    assert_eq!(status_after(&mut d, &wakes, 1), (Level::Info, "Path copied".to_string()));
    assert_eq!(controls.system.calls(), vec!["copy /w"]);

    // Open a file the system refuses: the refusal is shown, with the reason.
    // Rows sort by name, so the first one is denied.txt.
    d.run(Command::Move(Motion::Home));
    d.run(Command::Open);
    let (level, text) = status_after(&mut d, &wakes, 2);
    assert_eq!(level, Level::Error);
    assert_eq!(text, "Could not open denied.txt: access denied");
    assert!(!d.quit_requested());
}

/// Pump until the status bar says `wanted`, or give up and say what it said.
fn wait_for_status(d: &mut Driver, wanted: &str) -> Level {
    let start = Instant::now();
    loop {
        d.pump();
        if let Some(status) = d.app().status().filter(|s| s.text == wanted) {
            return status.level;
        }
        assert!(
            start.elapsed() < WAIT,
            "the status bar never said {wanted:?}; it says {:?}",
            d.app().status().map(|s| s.text.clone())
        );
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn deleting_and_copying_reach_the_system_through_the_driver() {
    let controls = scripted();
    let (_, wake) = wake_counter();
    let platform = Platform::with_system(Arc::clone(&controls.system) as Arc<dyn System>, wake);
    let mut d = Driver::new(
        Config {
            start: PathBuf::from("/w"),
            places: Vec::new(),
            meta: Metadata::default(),
            now_ms: 1_796_116_545_509,
            size: (1180.0, 720.0),
        },
        vec![Box::new(Lister(VecDeque::new())), Box::new(platform)],
    );
    d.pump();

    // Copy the last row: the path reaches the clipboard as a file, not as text.
    d.run(Command::Move(Motion::End));
    d.run(Command::Copy);
    assert_eq!(wait_for_status(&mut d, "1 item copied. Paste with Ctrl+V."), Level::Info);
    assert_eq!(controls.system.calls(), vec!["copy 1 files"]);

    // Delete it: the request reaches the Recycle Bin, and the answer comes
    // back as what the user is told.
    d.run(Command::Delete);
    assert_eq!(wait_for_status(&mut d, "Moved notes.md to the Recycle Bin"), Level::Info);
    // The path is the folder joined with the name, with this system's separator.
    let trashed = format!("trash {}", Path::new("/w").join("notes.md").display());
    assert_eq!(controls.system.calls(), vec!["copy 1 files".to_string(), trashed]);
    assert!(d.app().activity().is_none(), "and the operation is over");

    // One the system could not move is an error with the reason, not a success.
    d.run(Command::Move(Motion::Home));
    d.run(Command::Delete);
    assert_eq!(wait_for_status(&mut d, "Nothing was deleted \u{00B7} denied.txt: access denied"), Level::Error);
}

// ---- the real system ------------------------------------------------------------------

#[test]
fn the_sidebar_places_exist() {
    let places = sift_platform::places();
    assert!(!places.is_empty(), "there is always at least a root or a drive");
    for place in &places {
        assert!(!place.label.is_empty(), "{place:?}");
        assert!(place.path.is_absolute(), "{place:?}");
    }
    let labels: Vec<&str> = places.iter().map(|p| p.label.as_str()).collect();
    let mut unique = labels.clone();
    unique.sort_unstable();
    unique.dedup();
    assert_eq!(unique.len(), labels.len(), "no place is listed twice: {labels:?}");
    assert!(places.iter().any(|p| p.path.is_dir()), "at least one of them can be opened: {places:?}");
}

#[cfg(not(windows))]
#[test]
fn off_windows_the_real_system_says_it_is_unsupported() {
    assert!(!sift_platform::case_insensitive_paths());
    let (wakes, wake) = wake_counter();
    let mut p = Platform::new(wake);
    p.submit(open("/etc/hostname"));
    assert_eq!(
        next(&mut p),
        Event::ShellDone { verb: ShellVerb::Open, path: PathBuf::from("/etc/hostname"), result: Err(ShellError::Unsupported) }
    );
    p.submit(Effect::CopyText("x".to_string()));
    assert_eq!(next(&mut p), Event::Copied(Err(ClipboardError::Unsupported)));
    p.submit(Effect::ReadClipboard);
    assert_eq!(next(&mut p), Event::Clipboard(Err(ClipboardError::Unsupported)));

    // Nothing is deleted here at all: there is no Recycle Bin to delete to,
    // and nothing in Sift deletes any other way.
    let file = std::env::temp_dir().join(format!("sift-not-deleted-{}.txt", std::process::id()));
    std::fs::write(&file, b"still here").expect("write a file");
    p.submit(Effect::Trash { id: 1, paths: vec![file.clone()] });
    assert_eq!(next(&mut p), Event::Trashed { id: 1, result: Err(TrashError::Unsupported) });
    assert_eq!(std::fs::read(&file).expect("the file is untouched"), b"still here");
    std::fs::remove_file(&file).expect("tidy up");

    p.submit(Effect::CopyFiles { paths: vec![file.clone()], cut: false });
    assert_eq!(next(&mut p), Event::FilesCopied { count: 1, cut: false, result: Err(ClipboardError::Unsupported) });
    p.submit(Effect::ReadClipboardFiles);
    assert_eq!(next(&mut p), Event::ClipboardFiles(Err(ClipboardError::Unsupported)));
    p.submit(Effect::ForgetCut { paths: vec![file] });
    assert_eq!(next(&mut p), Event::CutForgotten(Err(ClipboardError::Unsupported)));
    expect_wakes(&wakes, 7);

    let e = sift_platform::rename_no_replace(Path::new("/tmp/a"), Path::new("/tmp/b")).expect_err("not here");
    assert_eq!(e.kind(), std::io::ErrorKind::Unsupported);
    assert_eq!(sift_platform::places().last().map(|p| p.path.clone()), Some(PathBuf::from("/")));
    // The one folder a session cannot do without is the user's own.
    let home: Vec<PathBuf> = std::env::var_os("HOME").map(PathBuf::from).into_iter().collect();
    assert_eq!(sift_platform::fixed_folders(), home);
}

/// Only calls that cannot put a window on screen are made here: a build machine
/// has nobody to dismiss one. Opening a missing file fails before any program is
/// chosen, and with the no-UI flag the shell reports that as a code.
#[cfg(windows)]
mod on_windows {
    use super::*;
    use sift_platform::Native;

    fn missing() -> PathBuf {
        std::env::temp_dir().join(format!("sift-no-such-item-{}.sift-test", std::process::id()))
    }

    #[test]
    fn paths_compare_without_case() {
        assert!(sift_platform::case_insensitive_paths());
    }

    #[test]
    fn opening_something_that_is_not_there_is_not_found() {
        let path = missing();
        assert!(!path.exists());
        assert_eq!(Native.shell(ShellVerb::Open, &path), Err(ShellError::NotFound));
    }

    #[test]
    fn revealing_something_that_is_not_there_is_not_found() {
        assert_eq!(Native.shell(ShellVerb::Reveal, &missing()), Err(ShellError::NotFound));
    }

    #[test]
    fn a_path_with_a_nul_never_reaches_the_shell() {
        let path = PathBuf::from("C:\\Windows\0\\..\\elsewhere");
        for verb in [ShellVerb::Open, ShellVerb::Reveal, ShellVerb::OpenWith, ShellVerb::Properties] {
            assert_eq!(Native.shell(verb, &path), Err(ShellError::InvalidPath), "{verb:?}");
        }
    }

    #[test]
    fn properties_and_open_with_of_something_that_is_not_there_are_not_found_and_show_nothing() {
        // Both verbs are allowed their windows, and the window Windows shows
        // for a file that is not there is a message box. Nobody would answer
        // it here, and this test would never end: that it ends is the test.
        assert_eq!(Native.shell(ShellVerb::Properties, &missing()), Err(ShellError::NotFound));
        assert_eq!(Native.shell(ShellVerb::OpenWith, &missing()), Err(ShellError::NotFound));
    }

    /// What Windows PowerShell prints for `script`, a line at a time.
    fn powershell(script: &str) -> Vec<String> {
        let out = std::process::Command::new("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-Command", script])
            .output()
            .expect("Windows PowerShell is part of Windows");
        String::from_utf8_lossy(&out.stdout).lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect()
    }

    /// The windows on the desktop, as a screen reader is told of them: one
    /// line each, the process that owns it, then its title. Asked of UI
    /// Automation and not of the process, whose "main window" is by
    /// definition one that no other window owns, and Windows gives a
    /// Properties dialog a hidden owner.
    const WINDOWS: &str = "Add-Type -AssemblyName UIAutomationClient; Add-Type -AssemblyName UIAutomationTypes; \
        $all = [System.Windows.Automation.AutomationElement]::RootElement.FindAll(\
        [System.Windows.Automation.TreeScope]::Children, [System.Windows.Automation.Condition]::TrueCondition); \
        foreach ($e in $all) { try { '' + $e.Current.ProcessId + ' ' + $e.Current.Name } catch { } }";

    /// The same, closing the windows of process `PID` whose title begins
    /// with `STEM`, the way a Close button closes them.
    const CLOSE: &str = "Add-Type -AssemblyName UIAutomationClient; Add-Type -AssemblyName UIAutomationTypes; \
        $all = [System.Windows.Automation.AutomationElement]::RootElement.FindAll(\
        [System.Windows.Automation.TreeScope]::Children, [System.Windows.Automation.Condition]::TrueCondition); \
        foreach ($e in $all) { try { if ($e.Current.ProcessId -eq PID -and $e.Current.Name.StartsWith('STEM')) { \
        $e.GetCurrentPattern([System.Windows.Automation.WindowPattern]::Pattern).Close() } } catch { } }";

    #[test]
    fn properties_opens_windows_own_dialog_and_it_outlives_the_thread_that_asked() {
        // The dialog is Windows', shown in this process. The application asks
        // from a worker that ends as soon as the shell has answered, and a
        // window dies with the thread it belongs to: so what has to be seen is
        // that the dialog is there after that thread has gone. A program
        // outside this one is asked, because looking for a window from here
        // would take `unsafe`, which this crate keeps in one file.
        //
        // It needs a desktop to open on, and leaves a dialog open if it fails
        // part of the way. So it runs on GitHub's build machines, where there
        // is one and the machine is discarded; anywhere else it says so.
        if std::env::var("GITHUB_ACTIONS").as_deref() != Ok("true") {
            eprintln!("SKIPPED: the Properties dialog is opened for real only on a CI machine");
            return;
        }
        let me = std::process::id();
        let stem = format!("sift-properties-{me}");
        let file = std::env::temp_dir().join(format!("{stem}.txt"));
        std::fs::write(&file, b"what the dialog is about").expect("a file to ask about");
        // Its title is the file's name and the word Properties. Whether the
        // name has its ending depends on a setting of Explorer's, so the
        // title is known by how it begins and how it ends.
        let mine = format!("{me} {stem}");
        let dialogs = || -> Vec<String> {
            powershell(WINDOWS).into_iter().filter(|w| w.starts_with(&mine) && w.ends_with("Properties")).collect()
        };

        assert_eq!(dialogs(), Vec::<String>::new(), "there is no such window before it is asked for");
        let asked = {
            let file = file.clone();
            std::thread::spawn(move || Native.shell(ShellVerb::Properties, &file))
        };
        let mut found = Vec::new();
        for _ in 0..30 {
            found = dialogs();
            if !found.is_empty() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(500));
        }
        if found.is_empty() {
            // Say everything that is known, once: a run costs ten minutes.
            let answered = if asked.is_finished() { format!("{:?}", asked.join()) } else { "has not answered".to_string() };
            panic!(
                "no window of this process ({me}) is titled '{stem}… Properties'. The request: {answered}. On the desktop:\n{}",
                powershell(WINDOWS).join("\n")
            );
        }
        assert_eq!(found.len(), 1, "one dialog: {found:?}");

        // The thread that asked has answered and ended, or is about to.
        for _ in 0..20 {
            if asked.is_finished() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(250));
        }
        assert!(asked.is_finished(), "the request returns once the dialog is up; it does not wait for it to be closed");
        assert_eq!(asked.join().expect("the request did not panic"), Ok(()));
        std::thread::sleep(std::time::Duration::from_millis(1500));
        assert_eq!(dialogs(), found, "and the dialog is still there after the thread that asked for it has gone");

        let _ = powershell(&CLOSE.replace("PID", &me.to_string()).replace("STEM", &stem));
        let mut left = dialogs();
        for _ in 0..20 {
            if left.is_empty() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(500));
            left = dialogs();
        }
        assert_eq!(left, Vec::<String>::new(), "the dialog closes when asked to");
        let _ = std::fs::remove_file(&file);
    }

    #[test]
    fn the_same_failures_arrive_through_the_runner() {
        let (wakes, wake) = wake_counter();
        let mut p = Platform::new(wake);
        let path = missing();
        p.submit(Effect::Shell { verb: ShellVerb::Open, path: path.clone() });
        assert_eq!(next(&mut p), Event::ShellDone { verb: ShellVerb::Open, path, result: Err(ShellError::NotFound) });
        expect_wakes(&wakes, 1);
        assert_eq!(p.in_flight(), 0);
    }

    /// There is one clipboard, and tests run side by side. Every test that
    /// uses the real one holds this for as long as it does.
    static THE_CLIPBOARD: Mutex<()> = Mutex::new(());

    fn the_clipboard() -> std::sync::MutexGuard<'static, ()> {
        // A test that failed while holding it has not broken the clipboard.
        THE_CLIPBOARD.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    #[test]
    fn files_survive_a_trip_through_the_clipboard_copied_or_cut() {
        let _alone = the_clipboard();
        // They need not exist: the clipboard holds names, not files.
        let dir = std::env::temp_dir();
        let paths = vec![
            dir.join("plain.txt"),
            dir.join("with spaces and ünïcödé — 日本語 🗂.txt"),
            dir.join("a folder"),
            PathBuf::from(r"\\server\share\on a share.docx"),
        ];

        Native.clipboard_set_files(&paths, false).expect("the clipboard accepts a list of files");
        assert_eq!(Native.clipboard_get_files(), Ok(ClipboardFiles { paths: paths.clone(), cut: false }));
        // A list of files is not text, and is not offered as text.
        assert_eq!(Native.clipboard_get(), Err(ClipboardError::NotText));

        // What was copied is never taken off the clipboard by a paste.
        Native.clipboard_forget(&paths).expect("forget");
        assert_eq!(Native.clipboard_get_files().map(|f| f.paths.len()), Ok(4));

        Native.clipboard_set_files(&paths, true).expect("the clipboard accepts a cut");
        assert_eq!(Native.clipboard_get_files(), Ok(ClipboardFiles { paths: paths.clone(), cut: true }));
        // Asked to forget some other list, it keeps what it has.
        Native.clipboard_forget(&paths[..2]).expect("forget");
        assert_eq!(Native.clipboard_get_files(), Ok(ClipboardFiles { paths: paths.clone(), cut: true }));
        // Asked to forget this one, it is emptied.
        Native.clipboard_forget(&paths).expect("forget");
        assert_eq!(Native.clipboard_get_files(), Ok(ClipboardFiles::default()));

        // Many names, to show the sizes are right: a miscount would cut the
        // list short or run past its end.
        let many: Vec<PathBuf> = (0..2_000).map(|i| dir.join(format!("file number {i:04} of many.dat"))).collect();
        Native.clipboard_set_files(&many, false).expect("the clipboard accepts 2,000 names");
        assert_eq!(Native.clipboard_get_files(), Ok(ClipboardFiles { paths: many, cut: false }));

        // Text on the clipboard is not a list of files, and forgetting a cut
        // leaves it alone.
        Native.clipboard_set("just some text").expect("the clipboard accepts text");
        assert_eq!(Native.clipboard_get_files(), Ok(ClipboardFiles::default()));
        Native.clipboard_forget(&paths).expect("forget");
        assert_eq!(Native.clipboard_get().as_deref(), Ok("just some text"));
    }

    #[test]
    fn the_real_recycle_bin_and_clipboard_answer_through_the_runner() {
        let _alone = the_clipboard();
        let (wakes, wake) = wake_counter();
        let mut p = Platform::new(wake);
        let file = std::env::temp_dir().join(format!("sift-runner-to-the-bin-{}.txt", std::process::id()));
        std::fs::write(&file, b"through the runner").expect("write a file");

        p.submit(Effect::CopyFiles { paths: vec![file.clone()], cut: true });
        assert_eq!(next(&mut p), Event::FilesCopied { count: 1, cut: true, result: Ok(()) });
        p.submit(Effect::ReadClipboardFiles);
        assert_eq!(next(&mut p), Event::ClipboardFiles(Ok(ClipboardFiles { paths: vec![file.clone()], cut: true })));
        p.submit(Effect::ForgetCut { paths: vec![file.clone()] });
        assert_eq!(next(&mut p), Event::CutForgotten(Ok(())));
        p.submit(Effect::ReadClipboardFiles);
        assert_eq!(next(&mut p), Event::ClipboardFiles(Ok(ClipboardFiles::default())));

        p.submit(Effect::Trash { id: 9, paths: vec![file.clone()] });
        assert_eq!(next(&mut p), Event::Trashed { id: 9, result: Ok(Trashed { recycled: 1, stopped_by: None }) });
        assert!(!file.exists(), "it has gone to the Recycle Bin");

        // A path that is not a full one is refused before the system is asked.
        let relative = PathBuf::from("not\\a\\full\\path.txt");
        p.submit(Effect::Trash { id: 10, paths: vec![relative.clone()] });
        assert_eq!(next(&mut p), Event::Trashed { id: 10, result: Err(TrashError::UnsafePath { path: relative }) });
        expect_wakes(&wakes, 6);
        assert_eq!(p.in_flight(), 0);
    }

    #[test]
    fn text_survives_a_trip_through_the_clipboard() {
        let _alone = the_clipboard();
        // Astral characters, a combining mark and a Windows path: UTF-16 with
        // surrogate pairs, which is where a length miscount would show.
        let text = "C:\\Users\\Zoë\\résumé — 日本語 🗂 e\u{301}.txt";
        Native.clipboard_set(text).expect("the clipboard accepts text");
        assert_eq!(Native.clipboard_get().as_deref(), Ok(text));

        // The empty string is a valid thing to copy, and comes back empty.
        Native.clipboard_set("").expect("the clipboard accepts an empty string");
        assert_eq!(Native.clipboard_get().as_deref(), Ok(""));

        // Large enough that a wrong byte count would truncate or overrun.
        let big = "0123456789abcdef".repeat(8_192);
        Native.clipboard_set(&big).expect("the clipboard accepts 128 KB");
        assert_eq!(Native.clipboard_get().map(|s| s.len()), Ok(big.len()));
    }

    #[test]
    fn the_folders_windows_keeps_track_of_are_the_users_own_and_the_systems() {
        // What Sift is told not to move by dragging. On any Windows there is
        // a user folder with a Desktop in it, and a Windows folder.
        let fixed = sift_platform::fixed_folders();
        let home = sift_platform::places().first().expect("at least one place").path.clone();
        assert!(fixed.contains(&home), "the user's own folder: {fixed:?}");
        assert!(fixed.iter().any(|p| p != &home && p.starts_with(&home)), "and folders inside it: {fixed:?}");
        assert!(fixed.iter().all(|p| p.is_absolute()), "{fixed:?}");
        let windows = std::env::var("SystemRoot").map(PathBuf::from).expect("SystemRoot is set");
        assert!(
            fixed.iter().any(|p| p.as_os_str().eq_ignore_ascii_case(windows.as_os_str())),
            "{} is among them: {fixed:?}",
            windows.display()
        );
        // The folders the sidebar shows are among them, wherever they have
        // been moved to: that is the point of asking Windows and not
        // guessing. The drives it shows after them are not folders to move.
        for place in sift_platform::places().iter().filter(|p| !p.label.ends_with(':')) {
            assert!(fixed.contains(&place.path), "{place:?} is not in {fixed:?}");
        }
    }

    #[test]
    fn the_places_start_with_the_user_folders_and_end_with_drives() {
        let places = sift_platform::places();
        let home = places.first().expect("at least one place");
        assert_eq!(home.label, "Home");
        assert!(home.path.is_dir());
        let last = places.last().expect("at least one place");
        assert!(last.label.len() == 2 && last.label.ends_with(':'), "the last place is a drive: {last:?}");
        let system_drive = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".to_string());
        assert!(places.iter().any(|p| p.label.eq_ignore_ascii_case(&system_drive)), "{places:?}");
    }
}
