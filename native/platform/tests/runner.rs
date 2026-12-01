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
use sift_core::ports::{Cancel, ClipboardError, ScanError, Scanner, ShellError, ShellVerb};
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
}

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
            show_hidden: false,
        },
        Effect::Reorder { generation: 8, data, sort: Sort::default(), filter: String::new(), show_hidden: false },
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
    assert!(refused.elapsed() < Duration::from_secs(5), "a refusal does not wait for anything");
    assert_eq!(p.in_flight(), MAX_IN_FLIGHT, "and no thread was added for them");
    assert!(!controls.system.calls().iter().any(|c| c.contains("one-too-many")), "the system was never asked");
    expect_wakes(&wakes, 3); // refusals wake the window too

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

    assert_eq!(p.in_flight(), 0, "a panicking call still gives its slot back");
    expect_wakes(&wakes, 2);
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
    expect_wakes(&wakes, 3);
    assert_eq!(sift_platform::places().last().map(|p| p.path.clone()), Some(PathBuf::from("/")));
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
        assert_eq!(Native.shell(ShellVerb::Open, &path), Err(ShellError::InvalidPath));
        assert_eq!(Native.shell(ShellVerb::Reveal, &path), Err(ShellError::InvalidPath));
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

    #[test]
    fn text_survives_a_trip_through_the_clipboard() {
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
