//! Watching the folder on screen for changes made by anything else.
//!
//! One watch at a time, on its own thread. The system call underneath —
//! `ReadDirectoryChangesW` on Windows — reports that *something* changed,
//! never what the folder now holds, so the answer to a change is always the
//! same: an event saying the folder changed, and the application reads it
//! again in full. What this module adds to the raw call is judgement about
//! when to say so:
//!
//! * **A burst is one report.** A copy of a thousand files is a thousand
//!   notices. They are gathered until they have been quiet for
//!   [`Timing::quiet_ms`], and reported once — or after [`Timing::max_ms`]
//!   however loud they still are, so that a long copy is not waited out to
//!   its end before the list moves.
//! * **Too many at once is a report too.** When the system's buffer fills
//!   before it can be read, it says so rather than dropping the overflow,
//!   and that is reported as a change like any other, with `many` set: the
//!   reading it causes is a full one either way.
//! * **A watch that fails is reported once and is over.** The thread ends.
//!   Nothing retries it and nothing spins: the folder is refreshed by hand
//!   from there, as it was before there was a watch.
//!
//! The thread is stopped by the [`Cancel`] it was given: asking for a watch
//! on another folder cancels the one before, and a wait in progress returns
//! [`WaitOutcome::Stopped`]. Nothing here polls the folder; the only clock
//! is the burst's, and it runs only while a burst is being gathered.

use crate::Native;
use sift_core::driver::{Backend, Wake};
use sift_core::ports::{Cancel, WatchError};
use sift_core::state::{Effect, Event};
use std::any::Any;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

/// How a wait for the next change in a watched folder ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WaitOutcome {
    /// Something in the folder changed.
    Changed,
    /// Changes came faster than they could be read: some were lost, and
    /// what is known is only that the folder is not as it was.
    Overflow,
    /// The time given ran out with nothing to report.
    TimedOut,
    /// The watch was stopped while waiting.
    Stopped,
    /// The wait itself failed. The watch is over.
    Failed(WatchError),
}

/// One running watch, as the operating system provides it.
pub trait WatchHandle: Send {
    /// Block until the folder changes, `timeout` runs out (no timeout waits
    /// until a change, a stop or a failure), the watch is stopped, or the
    /// wait fails. Called again after each answer for as long as the watch
    /// runs.
    fn wait(&mut self, timeout: Option<Duration>) -> WaitOutcome;
}

/// The operating-system calls a folder watch makes.
///
/// [`Native`] is the real one. The trait exists for the same reason as
/// [`System`](crate::System): so that the watcher's own behaviour — one
/// watch at a time, a burst gathered into one report, a failure reported
/// once — can be tested on any machine, with a stand-in that changes and
/// fails on demand.
pub trait WatchSystem: Send + Sync + 'static {
    /// Open a watch on `dir`. `stop` is the flag the watcher cancels when
    /// the watch is replaced; a wait in progress must notice it and return
    /// [`WaitOutcome::Stopped`].
    fn open(&self, dir: &Path, stop: Cancel) -> Result<Box<dyn WatchHandle>, WatchError>;
}

/// How long a burst of changes is gathered before it is reported.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Timing {
    /// How long the folder must have been quiet, after the last change of
    /// a burst, before the burst is reported.
    pub quiet_ms: u64,
    /// How long a burst may be gathered for, however loud it still is,
    /// before it is reported anyway.
    pub max_ms: u64,
}

impl Default for Timing {
    fn default() -> Timing {
        Timing { quiet_ms: 250, max_ms: 2_000 }
    }
}

/// A burst being gathered: when it began, when it last grew, and whether
/// any part of it was an overflow. The arithmetic is over milliseconds from
/// an arbitrary start, so that it can be tested without a clock.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Burst {
    first_ms: u64,
    last_ms: u64,
    many: bool,
}

impl Burst {
    fn new(now_ms: u64, many: bool) -> Burst {
        Burst { first_ms: now_ms, last_ms: now_ms, many }
    }

    fn note(&mut self, now_ms: u64, many: bool) {
        self.last_ms = now_ms;
        self.many |= many;
    }

    /// Whether the burst is ready to be reported: quiet for long enough, or
    /// gathered for as long as it is allowed to be.
    fn due(&self, now_ms: u64, timing: Timing) -> bool {
        now_ms.saturating_sub(self.first_ms) >= timing.max_ms
            || now_ms.saturating_sub(self.last_ms) >= timing.quiet_ms
    }

    /// How long to wait for the next change before the burst is due either
    /// way: the nearer of the two deadlines.
    fn wait_ms(&self, now_ms: u64, timing: Timing) -> u64 {
        let quiet_left = self.last_ms.saturating_add(timing.quiet_ms).saturating_sub(now_ms);
        let max_left = self.first_ms.saturating_add(timing.max_ms).saturating_sub(now_ms);
        quiet_left.min(max_left)
    }
}

/// The watch that is running, if one is.
struct Running {
    dir: PathBuf,
    stop: Cancel,
    /// Set to `false` by the watch's thread as it ends, so that asking for
    /// the same folder again after a failure is not mistaken for asking for
    /// the watch that is already there.
    alive: Arc<AtomicBool>,
}

/// The backend that carries out [`Effect::Watch`].
pub struct Watcher {
    system: Arc<dyn WatchSystem>,
    tx: Sender<Event>,
    rx: Receiver<Event>,
    wake: Wake,
    timing: Timing,
    current: Option<Running>,
}

fn panic_text(payload: &(dyn Any + Send)) -> String {
    if let Some(s) = payload.downcast_ref::<&str>() {
        (*s).to_string()
    } else if let Some(s) = payload.downcast_ref::<String>() {
        s.clone()
    } else {
        "panic with a non-text payload".to_string()
    }
}

impl Watcher {
    /// A watcher for the system this build is running on.
    pub fn new(wake: Wake) -> Watcher {
        Watcher::with_system(Arc::new(Native), wake)
    }

    /// A watcher for a given system. Tests pass a stand-in.
    pub fn with_system(system: Arc<dyn WatchSystem>, wake: Wake) -> Watcher {
        Watcher::with_timing(system, wake, Timing::default())
    }

    /// A watcher for a given system, gathering bursts by `timing`. Tests
    /// pass a shorter one so that a burst does not take a quarter of a
    /// second to settle.
    pub fn with_timing(system: Arc<dyn WatchSystem>, wake: Wake, timing: Timing) -> Watcher {
        let (tx, rx) = channel();
        Watcher { system, tx, rx, wake, timing, current: None }
    }

    /// The folder being watched, if one is.
    pub fn watching(&self) -> Option<&Path> {
        self.current.as_ref().map(|r| r.dir.as_path())
    }

    /// The next finished result, waiting up to `timeout` for it. For tests.
    pub fn wait(&mut self, timeout: Duration) -> Option<Event> {
        self.rx.recv_timeout(timeout).ok()
    }

    /// Queue an answer produced on the calling thread.
    fn answer(&self, event: Event) {
        if self.tx.send(event).is_ok() {
            (self.wake)();
        }
    }
}

impl Backend for Watcher {
    fn name(&self) -> &'static str {
        "watcher"
    }

    /// Start `effect` if it is a watch request. Anything else is handed back.
    ///
    /// A request for the folder already being watched is answered by doing
    /// nothing: the watch is already there. Any other request stops the
    /// watch there was — its thread is told, and ends itself — and opens a
    /// new one. A folder that cannot be watched is answered at once with
    /// [`Event::WatchFailed`], and no watch is left running.
    fn submit(&mut self, effect: Effect) -> Option<Effect> {
        let Effect::Watch { dir } = effect else { return Some(effect) };

        if let Some(running) = &self.current {
            if running.dir == dir && running.alive.load(Ordering::SeqCst) {
                return None;
            }
        }
        if let Some(running) = self.current.take() {
            running.stop.cancel();
        }

        let stop = Cancel::new();
        let handle = match self.system.open(&dir, stop.clone()) {
            Ok(handle) => handle,
            Err(error) => {
                self.answer(Event::WatchFailed { dir, error });
                return None;
            }
        };
        let alive = Arc::new(AtomicBool::new(true));
        let tx = self.tx.clone();
        let wake = Arc::clone(&self.wake);
        let timing = self.timing;
        let thread_dir = dir.clone();
        let thread_stop = stop.clone();
        let thread_alive = Arc::clone(&alive);
        let spawned = thread::Builder::new().name("sift-watch".to_string()).spawn(move || {
            let outcome = catch_unwind(AssertUnwindSafe(|| {
                run(thread_dir.clone(), handle, &thread_stop, &thread_alive, &tx, &wake, timing);
            }));
            if let Err(payload) = outcome {
                thread_alive.store(false, Ordering::SeqCst);
                let event = Event::WatchFailed {
                    dir: thread_dir,
                    error: WatchError::Panicked { message: panic_text(payload.as_ref()) },
                };
                if tx.send(event).is_ok() {
                    wake();
                }
            }
            thread_alive.store(false, Ordering::SeqCst);
        });
        match spawned {
            Ok(_) => self.current = Some(Running { dir, stop, alive }),
            Err(_) => self.answer(Event::WatchFailed { dir, error: WatchError::WorkerGone }),
        }
        None
    }

    /// The next finished result, if one is waiting. Never blocks.
    fn poll(&mut self) -> Option<Event> {
        self.rx.try_recv().ok()
    }
}

/// A watch's thread: wait, gather, report, until stopped or failed.
fn run(
    dir: PathBuf,
    mut handle: Box<dyn WatchHandle>,
    stop: &Cancel,
    alive: &AtomicBool,
    tx: &Sender<Event>,
    wake: &Wake,
    timing: Timing,
) {
    let start = Instant::now();
    let now_ms = || u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX);
    let mut burst: Option<Burst> = None;
    loop {
        if stop.is_cancelled() {
            return;
        }
        let timeout = burst.map(|b| Duration::from_millis(b.wait_ms(now_ms(), timing)));
        match handle.wait(timeout) {
            WaitOutcome::Changed => note(&mut burst, now_ms(), false),
            WaitOutcome::Overflow => note(&mut burst, now_ms(), true),
            WaitOutcome::TimedOut => {}
            WaitOutcome::Stopped => return,
            WaitOutcome::Failed(error) => {
                // Marked over before it is reported, so that the report's
                // arrival can never be taken for a watch still running.
                alive.store(false, Ordering::SeqCst);
                if tx.send(Event::WatchFailed { dir, error }).is_ok() {
                    wake();
                }
                return;
            }
        }
        if let Some(b) = burst {
            if b.due(now_ms(), timing) {
                burst = None;
                let event = Event::FolderChanged { dir: dir.clone(), many: b.many };
                if tx.send(event).is_ok() {
                    wake();
                }
            }
        }
    }
}

fn note(burst: &mut Option<Burst>, now_ms: u64, many: bool) {
    match burst {
        Some(b) => b.note(now_ms, many),
        None => *burst = Some(Burst::new(now_ms, many)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TIMING: Timing = Timing { quiet_ms: 250, max_ms: 2_000 };

    #[test]
    fn a_burst_is_due_when_it_has_been_quiet_long_enough() {
        let mut b = Burst::new(1_000, false);
        assert!(!b.due(1_000, TIMING));
        b.note(1_100, false);
        assert!(!b.due(1_349, TIMING), "249 ms of quiet is not enough");
        assert!(b.due(1_350, TIMING), "250 ms after the last change");
    }

    #[test]
    fn a_burst_that_never_goes_quiet_is_due_at_its_limit() {
        let mut b = Burst::new(0, false);
        for t in (100..2_000).step_by(100) {
            b.note(t, false);
            assert!(!b.due(t, TIMING), "still gathering at {t}");
        }
        b.note(2_000, false);
        assert!(b.due(2_000, TIMING), "two seconds of noise is reported anyway");
    }

    #[test]
    fn the_wait_for_a_burst_is_the_nearer_of_its_two_deadlines() {
        let b = Burst::new(1_000, false);
        assert_eq!(b.wait_ms(1_000, TIMING), 250, "the quiet deadline is the nearer");
        let mut b = Burst::new(0, false);
        b.note(1_900, false);
        assert_eq!(b.wait_ms(1_900, TIMING), 100, "near the limit, the limit is the nearer");
        assert_eq!(b.wait_ms(9_999, TIMING), 0, "past both, no wait at all");
    }

    #[test]
    fn an_overflow_anywhere_in_a_burst_marks_the_whole_report() {
        let mut b = Burst::new(0, false);
        b.note(10, false);
        assert!(!b.many);
        b.note(20, true);
        assert!(b.many);
        b.note(30, false);
        assert!(b.many, "and it is not unmarked by an ordinary change after it");
    }
}
