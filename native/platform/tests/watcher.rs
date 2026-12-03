//! The folder watcher, against a system that changes and fails on demand.
//!
//! The real watch is a Windows call and cannot run here. What can is
//! everything around it: that a burst of changes is one report, that an
//! overflow is a report with `many` set, that a failure is reported once
//! and ends the watch, and that asking for another folder stops the watch
//! there was. The stand-in's waits honour their timeout and their stop
//! flag the way the real one's do, only faster.

use sift_core::driver::Backend;
use sift_core::ports::{Cancel, WatchError};
use sift_core::state::{Effect, Event};
use sift_platform::{Timing, WaitOutcome, WatchHandle, WatchSystem, Watcher};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Bursts settle in 30 ms here rather than 250, so the tests are not the
/// slowest thing in the suite.
const FAST: Timing = Timing { quiet_ms: 30, max_ms: 120 };

/// What the stand-in's handles hand back, in order, shared between them:
/// whichever watch is waiting takes the next one.
#[derive(Default)]
struct Script {
    outcomes: Mutex<VecDeque<WaitOutcome>>,
    opened: Mutex<Vec<PathBuf>>,
    stops: Mutex<Vec<Cancel>>,
    fail_open: Mutex<Option<WatchError>>,
}

impl Script {
    fn push(&self, outcome: WaitOutcome) {
        self.outcomes.lock().expect("script lock").push_back(outcome);
    }

    fn opened(&self) -> Vec<PathBuf> {
        self.opened.lock().expect("script lock").clone()
    }
}

struct Handle {
    script: Arc<Script>,
    stop: Cancel,
}

impl WatchHandle for Handle {
    fn wait(&mut self, timeout: Option<Duration>) -> WaitOutcome {
        let deadline = timeout.map(|t| std::time::Instant::now() + t);
        loop {
            if self.stop.is_cancelled() {
                return WaitOutcome::Stopped;
            }
            if let Some(outcome) = self.script.outcomes.lock().expect("script lock").pop_front() {
                return outcome;
            }
            match deadline {
                Some(at) if std::time::Instant::now() >= at => return WaitOutcome::TimedOut,
                _ => std::thread::sleep(Duration::from_millis(1)),
            }
        }
    }
}

struct StandIn(Arc<Script>);

impl WatchSystem for StandIn {
    fn open(&self, dir: &Path, stop: Cancel) -> Result<Box<dyn WatchHandle>, WatchError> {
        if let Some(error) = self.0.fail_open.lock().expect("script lock").take() {
            return Err(error);
        }
        self.0.opened.lock().expect("script lock").push(dir.to_path_buf());
        self.0.stops.lock().expect("script lock").push(stop.clone());
        Ok(Box::new(Handle { script: Arc::clone(&self.0), stop }))
    }
}

fn watcher(script: &Arc<Script>) -> Watcher {
    Watcher::with_timing(Arc::new(StandIn(Arc::clone(script))), Arc::new(|| {}), FAST)
}

fn watch(w: &mut Watcher, dir: &str) {
    assert!(w.submit(Effect::Watch { dir: PathBuf::from(dir) }).is_none(), "the watch was claimed");
}

#[test]
fn a_change_is_reported_once_the_burst_goes_quiet() {
    let script = Arc::new(Script::default());
    let mut w = watcher(&script);
    watch(&mut w, "/w");
    script.push(WaitOutcome::Changed);

    let event = w.wait(Duration::from_secs(5)).expect("the change is reported");
    assert_eq!(event, Event::FolderChanged { dir: PathBuf::from("/w"), many: false });
    assert!(w.wait(Duration::from_millis(300)).is_none(), "and it is reported once, not once per notice");
}

#[test]
fn a_burst_of_changes_is_one_report() {
    let script = Arc::new(Script::default());
    let mut w = watcher(&script);
    watch(&mut w, "/w");
    for _ in 0..6 {
        script.push(WaitOutcome::Changed);
    }

    let event = w.wait(Duration::from_secs(5)).expect("the burst is reported");
    assert_eq!(event, Event::FolderChanged { dir: PathBuf::from("/w"), many: false });
    assert!(w.wait(Duration::from_millis(300)).is_none(), "six notices, one report");
}

#[test]
fn an_overflow_is_a_report_with_many_set() {
    let script = Arc::new(Script::default());
    let mut w = watcher(&script);
    watch(&mut w, "/w");
    script.push(WaitOutcome::Changed);
    script.push(WaitOutcome::Overflow);

    let event = w.wait(Duration::from_secs(5)).expect("the overflow is reported");
    assert_eq!(event, Event::FolderChanged { dir: PathBuf::from("/w"), many: true });
}

#[test]
fn a_failed_wait_is_reported_once_and_the_watch_is_over() {
    let script = Arc::new(Script::default());
    let mut w = watcher(&script);
    watch(&mut w, "/w");
    script.push(WaitOutcome::Failed(WatchError::AccessDenied { path: PathBuf::from("/w") }));

    let event = w.wait(Duration::from_secs(5)).expect("the failure is reported");
    assert_eq!(
        event,
        Event::WatchFailed { dir: PathBuf::from("/w"), error: WatchError::AccessDenied { path: PathBuf::from("/w") } }
    );
    assert!(w.wait(Duration::from_millis(200)).is_none(), "once, and then nothing");

    // Asked again — a folder shown again after leaving it — the watch is
    // opened again, not mistaken for the one that failed.
    watch(&mut w, "/w");
    assert_eq!(script.opened(), vec![PathBuf::from("/w"), PathBuf::from("/w")]);
    script.push(WaitOutcome::Changed);
    let event = w.wait(Duration::from_secs(5)).expect("the new watch reports");
    assert_eq!(event, Event::FolderChanged { dir: PathBuf::from("/w"), many: false });
}

#[test]
fn asking_for_another_folder_stops_the_watch_there_was() {
    let script = Arc::new(Script::default());
    let mut w = watcher(&script);
    watch(&mut w, "/a");
    watch(&mut w, "/b");

    assert_eq!(script.opened(), vec![PathBuf::from("/a"), PathBuf::from("/b")]);
    let stops = script.stops.lock().expect("script lock").clone();
    assert!(stops[0].is_cancelled(), "the first watch was told to stop");
    assert!(!stops[1].is_cancelled(), "the second was not");
    assert_eq!(w.watching(), Some(Path::new("/b")));

    // News is about the folder now watched, and the stopped watch says nothing.
    std::thread::sleep(Duration::from_millis(50));
    script.push(WaitOutcome::Changed);
    let event = w.wait(Duration::from_secs(5)).expect("the new watch reports");
    assert_eq!(event, Event::FolderChanged { dir: PathBuf::from("/b"), many: false });
    assert!(w.wait(Duration::from_millis(300)).is_none(), "nothing arrives from the watch that was stopped");
}

#[test]
fn asking_for_the_folder_already_watched_opens_no_second_watch() {
    let script = Arc::new(Script::default());
    let mut w = watcher(&script);
    watch(&mut w, "/w");
    watch(&mut w, "/w");
    assert_eq!(script.opened(), vec![PathBuf::from("/w")]);
}

#[test]
fn a_folder_that_cannot_be_watched_is_answered_at_once() {
    let script = Arc::new(Script::default());
    *script.fail_open.lock().expect("script lock") =
        Some(WatchError::NotFound { path: PathBuf::from("/gone") });
    let mut w = watcher(&script);
    watch(&mut w, "/gone");

    let event = w.wait(Duration::from_secs(5)).expect("the refusal is reported");
    assert_eq!(
        event,
        Event::WatchFailed { dir: PathBuf::from("/gone"), error: WatchError::NotFound { path: PathBuf::from("/gone") } }
    );
    assert_eq!(w.watching(), None, "and no watch is left running");
}

#[test]
fn effects_that_are_not_a_watch_are_handed_back() {
    let script = Arc::new(Script::default());
    let mut w = watcher(&script);
    let effect = Effect::CopyText("x".to_string());
    assert_eq!(w.submit(effect), Some(Effect::CopyText("x".to_string())));
    assert_eq!(w.name(), "watcher");
}
