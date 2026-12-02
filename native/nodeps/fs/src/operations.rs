//! Running file operations on worker threads.
//!
//! The same shape as [`Workers`](crate::Workers): one thread per operation, a
//! channel back, and a wake so the window comes to collect. What is different
//! is that an operation is long, says how far it has got, and can be told to
//! stop.
//!
//! * **Progress is the latest word, not a history.** A copy that reports ten
//!   times a second to a window that is minimised would otherwise leave an
//!   hour of stale reports to be worked through when it is restored. Reports
//!   that are waiting behind one another are collapsed into the last of them.
//! * **Stopping is a request.** [`Effect::StopOp`] raises a flag the operation
//!   looks at between pieces of work. It answers when it has tidied up, with
//!   an [`Outcome`] that says how far it got.
//! * **Closing the window stops what is running.** Dropping the backend
//!   raises every flag and then waits a short while for the operations to
//!   answer, so that a copy is not cut off between two writes with half a
//!   file left under the name of a whole one. An operation stuck on a drive
//!   that has stopped answering is not waited for past [`SHUTDOWN_WAIT`].
//! * **A panic is an answer.** It is caught on the operation's own thread and
//!   comes back as a failure of that operation.

use crate::ops::{self, RenameFn};
use sift_core::driver::{Backend, Wake};
use sift_core::ops::{OpError, Outcome, Progress, Request};
use sift_core::ports::Cancel;
use sift_core::state::{Effect, Event};
use std::any::Any;
use std::collections::HashMap;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

/// How long dropping the backend waits for running operations to stop.
pub const SHUTDOWN_WAIT: Duration = Duration::from_secs(3);

/// The file-operation side of the application.
pub struct Operations {
    rename: RenameFn,
    tx: Sender<Event>,
    rx: Receiver<Event>,
    wake: Wake,
    /// The stop flag of every operation that has not answered yet.
    running: HashMap<u64, Cancel>,
    /// An event taken off the channel while looking for newer progress, and
    /// not yet handed on.
    held: Option<Event>,
    patience: Duration,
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

/// The next event to hand on: `held` if there is one, else the next from
/// `pull`. A progress report gives way to any newer report on the same
/// operation that is already waiting; the first event that is something else
/// is kept in `held` for next time, so nothing is lost or reordered.
fn next_event(held: &mut Option<Event>, mut pull: impl FnMut() -> Option<Event>) -> Option<Event> {
    let mut event = held.take().or_else(&mut pull)?;
    while let Event::OpProgress { id, .. } = &event {
        match pull() {
            Some(Event::OpProgress { id: newer, progress }) if newer == *id => {
                event = Event::OpProgress { id: newer, progress };
            }
            Some(other) => {
                *held = Some(other);
                break;
            }
            None => break,
        }
    }
    Some(event)
}

impl Operations {
    /// `rename` is what a move within a drive is done with: it must refuse to
    /// replace. See [`RenameFn`].
    pub fn new(rename: RenameFn, wake: Wake) -> Operations {
        let (tx, rx) = channel();
        Operations { rename, tx, rx, wake, running: HashMap::new(), held: None, patience: SHUTDOWN_WAIT }
    }

    /// How long dropping this waits for running operations, in place of
    /// [`SHUTDOWN_WAIT`].
    pub fn with_patience(mut self, wait: Duration) -> Operations {
        self.patience = wait;
        self
    }

    /// Operations that have been started and have not answered.
    pub fn running(&self) -> usize {
        self.running.len()
    }

    /// The next event, waiting up to `timeout` for it. For tests and for
    /// anything without a window; the window polls instead.
    pub fn wait(&mut self, timeout: Duration) -> Option<Event> {
        let deadline = Instant::now() + timeout;
        loop {
            let rx = &self.rx;
            if let Some(event) = next_event(&mut self.held, || rx.try_recv().ok()) {
                self.note(&event);
                return Some(event);
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return None;
            }
            // Timed out or every sender is gone: either way, nothing.
            self.held = Some(self.rx.recv_timeout(left).ok()?);
        }
    }

    /// An operation that has answered is no longer running.
    fn note(&mut self, event: &Event) {
        if let Event::OpDone { id, .. } = event {
            self.running.remove(id);
        }
    }

    fn start(&mut self, id: u64, request: Request) {
        let cancel = Cancel::new();
        self.running.insert(id, cancel.clone());
        let rename = self.rename;
        let tx = self.tx.clone();
        let wake = Arc::clone(&self.wake);
        let spawned = thread::Builder::new().name("sift-fileop".to_string()).spawn(move || {
            let mut report = |progress: Progress| {
                // A closed channel means the application is going away and
                // nobody is watching; the operation still runs to its end.
                if tx.send(Event::OpProgress { id, progress }).is_ok() {
                    wake();
                }
            };
            let outcome = catch_unwind(AssertUnwindSafe(|| ops::run(&request, rename, &cancel, &mut report)))
                .unwrap_or_else(|payload| {
                    Outcome::refused(OpError::Panicked { message: panic_text(payload.as_ref()) })
                });
            if tx.send(Event::OpDone { id, outcome }).is_ok() {
                wake();
            }
        });
        if spawned.is_err() {
            let outcome = Outcome::refused(OpError::WorkerGone);
            if self.tx.send(Event::OpDone { id, outcome }).is_ok() {
                (self.wake)();
            }
        }
    }
}

impl Backend for Operations {
    fn name(&self) -> &'static str {
        "ops"
    }

    /// Start a file operation, or pass on a request to stop one. Anything
    /// else is handed back.
    fn submit(&mut self, effect: Effect) -> Option<Effect> {
        match effect {
            Effect::FileOp { id, request } => {
                self.start(id, request);
                None
            }
            Effect::StopOp { id } => {
                // One that has already answered has nothing left to stop.
                if let Some(cancel) = self.running.get(&id) {
                    cancel.cancel();
                }
                None
            }
            other => Some(other),
        }
    }

    /// The next event, if one is waiting. Never blocks.
    fn poll(&mut self) -> Option<Event> {
        let rx = &self.rx;
        let event = next_event(&mut self.held, || rx.try_recv().ok())?;
        self.note(&event);
        Some(event)
    }
}

impl Drop for Operations {
    fn drop(&mut self) {
        for cancel in self.running.values() {
            cancel.cancel();
        }
        if let Some(event) = self.held.take() {
            self.note(&event);
        }
        let deadline = Instant::now() + self.patience;
        while !self.running.is_empty() {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            match self.rx.recv_timeout(left) {
                Ok(event) => self.note(&event),
                Err(_) => break,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    fn progress(id: u64, items_done: u64) -> Event {
        Event::OpProgress { id, progress: Progress { items_done, items_total: 9, ..Progress::default() } }
    }

    fn done(id: u64) -> Event {
        Event::OpDone { id, outcome: Outcome::default() }
    }

    /// Everything `next_event` hands on from `queue`, in order.
    fn drain(queue: Vec<Event>) -> Vec<Event> {
        let mut queue: VecDeque<Event> = queue.into();
        let mut held = None;
        let mut out = Vec::new();
        while let Some(event) = next_event(&mut held, || queue.pop_front()) {
            out.push(event);
        }
        assert!(held.is_none(), "nothing may be left behind");
        out
    }

    #[test]
    fn reports_waiting_behind_one_another_collapse_into_the_last() {
        let got = drain(vec![progress(1, 1), progress(1, 2), progress(1, 3), done(1)]);
        assert_eq!(got, vec![progress(1, 3), done(1)]);
    }

    #[test]
    fn the_answer_is_never_swallowed_or_overtaken() {
        // The last thing an operation says is that it is done; reports that
        // come after it belong to another operation and stay after it.
        let got = drain(vec![progress(1, 1), done(1), progress(2, 1), progress(2, 2)]);
        assert_eq!(got, vec![progress(1, 1), done(1), progress(2, 2)]);
        assert_eq!(drain(vec![done(1)]), vec![done(1)]);
        assert_eq!(drain(Vec::new()), Vec::new());
    }

    #[test]
    fn reports_on_different_operations_are_not_merged() {
        let got = drain(vec![progress(1, 4), progress(2, 1), progress(1, 5)]);
        assert_eq!(got, vec![progress(1, 4), progress(2, 1), progress(1, 5)]);
    }

    #[test]
    fn a_report_alone_is_handed_on_at_once() {
        // Nothing newer is waiting: it is not held back in the hope of one.
        let mut queue: VecDeque<Event> = vec![progress(1, 1)].into();
        let mut held = None;
        assert_eq!(next_event(&mut held, || queue.pop_front()), Some(progress(1, 1)));
        assert!(held.is_none());
        assert_eq!(next_event(&mut held, || queue.pop_front()), None);
    }
}
