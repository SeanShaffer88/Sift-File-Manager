//! Running the core's computational effects on worker threads.
//!
//! One short-lived thread per request. That is deliberate: a thread costs tens of
//! microseconds to start, which is nothing next to reading a directory, and it
//! means a request that hangs — a network share that has stopped answering —
//! occupies only itself. The next navigation gets a fresh thread and is not
//! queued behind the stuck one.
//!
//! The price is that stuck threads accumulate, so they are counted, and past
//! [`MAX_IN_FLIGHT`] a new scan is refused with `ScanError::Busy` instead of
//! adding to the pile.
//!
//! A panic inside a scanner is caught on its own thread and comes back as an
//! ordinary error event. The application does not go down with it.

use sift_core::driver::{Backend, Wake};
use sift_core::effects::perform;
use sift_core::ports::{Cancel, ScanError, Scanner};
use sift_core::state::{Effect, Event};
use std::any::Any;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

/// Scans allowed to run at once before new ones are refused.
pub const MAX_IN_FLIGHT: usize = 16;

/// The worker side of the application.
pub struct Workers {
    scanner: Arc<dyn Scanner>,
    tx: Sender<Event>,
    rx: Receiver<Event>,
    wake: Wake,
    scans: Arc<AtomicUsize>,
    /// The cancel flag of the most recent load, raised when a newer one starts.
    latest_load: Option<Cancel>,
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

/// What to report if the work for an effect cannot be completed at all.
#[derive(Clone)]
enum Fallback {
    Load { generation: u64, dir: PathBuf },
    Reorder,
}

impl Fallback {
    fn panicked(self, message: String) -> Event {
        match self {
            Fallback::Load { generation, dir } => {
                let error = ScanError::Panicked { path: dir.clone(), message };
                Event::Loaded { generation, dir, result: Err(error) }
            }
            Fallback::Reorder => Event::WorkerFailed { task: "sorting", message },
        }
    }

    fn not_started(self, e: &std::io::Error) -> Event {
        match self {
            Fallback::Load { generation, dir } => {
                let error = ScanError::Io { path: dir.clone(), kind: e.kind(), message: e.to_string() };
                Event::Loaded { generation, dir, result: Err(error) }
            }
            Fallback::Reorder => Event::WorkerFailed { task: "sorting", message: e.to_string() },
        }
    }
}

impl Workers {
    pub fn new(scanner: Arc<dyn Scanner>, wake: Wake) -> Workers {
        let (tx, rx) = channel();
        Workers { scanner, tx, rx, wake, scans: Arc::new(AtomicUsize::new(0)), latest_load: None }
    }

    /// Scans currently running, including any that are stuck.
    pub fn in_flight(&self) -> usize {
        self.scans.load(Ordering::SeqCst)
    }

    /// Queue an event produced on the calling thread.
    fn finish(&self, event: Event) {
        if self.tx.send(event).is_ok() {
            (self.wake)();
        }
    }

    /// The next finished result, waiting up to `timeout` for it. For tests and
    /// for the headless `--dump` path; the window polls instead.
    pub fn wait(&mut self, timeout: Duration) -> Option<Event> {
        match self.rx.recv_timeout(timeout) {
            Ok(event) => Some(event),
            Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => None,
        }
    }
}

impl Backend for Workers {
    fn name(&self) -> &'static str {
        "fs"
    }

    /// Start `effect` on a worker if it is a computational one. Anything else —
    /// shell verbs, the clipboard, quitting — is handed back for the platform
    /// layer.
    fn submit(&mut self, effect: Effect) -> Option<Effect> {
        let (fallback, cancel, counted) = match &effect {
            Effect::Load { generation, dir, .. } => {
                // Whoever asked for the previous listing no longer wants it.
                if let Some(previous) = self.latest_load.take() {
                    previous.cancel();
                }
                let in_flight = self.in_flight();
                if in_flight >= MAX_IN_FLIGHT {
                    let error = ScanError::Busy { in_flight };
                    self.finish(Event::Loaded { generation: *generation, dir: dir.clone(), result: Err(error) });
                    return None;
                }
                let cancel = Cancel::new();
                self.latest_load = Some(cancel.clone());
                (Fallback::Load { generation: *generation, dir: dir.clone() }, cancel, true)
            }
            Effect::Reorder { .. } => (Fallback::Reorder, Cancel::new(), false),
            _ => return Some(effect),
        };

        let scanner = Arc::clone(&self.scanner);
        let tx = self.tx.clone();
        let wake = Arc::clone(&self.wake);
        let scans = Arc::clone(&self.scans);
        if counted {
            scans.fetch_add(1, Ordering::SeqCst);
        }
        // Kept on this side in case the thread cannot even be created.
        let spare = fallback.clone();
        let spawned = thread::Builder::new().name("sift-worker".to_string()).spawn(move || {
            let outcome = catch_unwind(AssertUnwindSafe(|| perform(effect, scanner.as_ref(), &cancel)));
            let event = match outcome {
                Ok(Ok(event)) => event,
                // `submit` only sends computational effects here, so this arm is
                // unreachable; it reports rather than assumes.
                Ok(Err(_)) => fallback.panicked("a non-computational effect reached a worker".to_string()),
                Err(payload) => fallback.panicked(panic_text(payload.as_ref())),
            };
            if counted {
                scans.fetch_sub(1, Ordering::SeqCst);
            }
            // A closed channel means the application is shutting down and nobody
            // is waiting for this result; there is nothing to report it to.
            if tx.send(event).is_ok() {
                wake();
            }
        });
        if let Err(e) = spawned {
            if counted {
                self.scans.fetch_sub(1, Ordering::SeqCst);
            }
            self.finish(spare.not_started(&e));
        }
        None
    }

    /// The next finished result, if one is waiting. Never blocks.
    fn poll(&mut self) -> Option<Event> {
        self.rx.try_recv().ok()
    }
}
