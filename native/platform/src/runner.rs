//! Carrying out the effects that need an operating system, off the calling thread.
//!
//! Same shape as the file-system workers, for the same reasons. One short-lived
//! thread per request, so a shell call that hangs on a dead network path holds up
//! nothing but itself. Threads that are stuck are counted, and past
//! [`MAX_IN_FLIGHT`] a new request is refused with a reason instead of adding to
//! the pile. A panic inside a call is caught on its own thread and comes back as
//! an ordinary failure. Whatever happens, every request is answered exactly once.

use crate::{Native, System};
use sift_core::driver::{Backend, Wake};
use sift_core::ports::{ClipboardError, ShellError, ShellVerb, TrashError};
use sift_core::state::{Effect, Event};
use std::any::Any;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

/// Requests allowed to be in progress at once before new ones are refused.
pub const MAX_IN_FLIGHT: usize = 16;

pub struct Platform {
    system: Arc<dyn System>,
    tx: Sender<Event>,
    rx: Receiver<Event>,
    wake: Wake,
    in_flight: Arc<AtomicUsize>,
}

/// One unit of work, taken out of the effect that asked for it.
enum Request {
    Shell { verb: ShellVerb, path: PathBuf },
    Copy(String),
    Paste,
    Trash { id: u64, paths: Vec<PathBuf> },
    CopyFiles { paths: Vec<PathBuf>, cut: bool },
    PasteFiles,
    ForgetCut { paths: Vec<PathBuf> },
}

/// Why a request was never put to the system.
enum Unstarted {
    Overloaded(usize),
    NoThread,
}

impl Unstarted {
    fn shell(&self) -> ShellError {
        match self {
            Unstarted::Overloaded(in_flight) => ShellError::Overloaded { in_flight: *in_flight },
            Unstarted::NoThread => ShellError::WorkerGone,
        }
    }

    fn clipboard(&self) -> ClipboardError {
        match self {
            Unstarted::Overloaded(in_flight) => ClipboardError::Overloaded { in_flight: *in_flight },
            Unstarted::NoThread => ClipboardError::WorkerGone,
        }
    }

    fn trash(&self) -> TrashError {
        match self {
            Unstarted::Overloaded(in_flight) => TrashError::Overloaded { in_flight: *in_flight },
            Unstarted::NoThread => TrashError::WorkerGone,
        }
    }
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

/// Run `f`, turning a panic into its message.
fn guarded<T>(f: impl FnOnce() -> T) -> Result<T, String> {
    catch_unwind(AssertUnwindSafe(f)).map_err(|payload| panic_text(payload.as_ref()))
}

impl Request {
    fn from_effect(effect: Effect) -> Result<Request, Effect> {
        match effect {
            Effect::Shell { verb, path } => Ok(Request::Shell { verb, path }),
            Effect::CopyText(text) => Ok(Request::Copy(text)),
            Effect::ReadClipboard => Ok(Request::Paste),
            Effect::Trash { id, paths } => Ok(Request::Trash { id, paths }),
            Effect::CopyFiles { paths, cut } => Ok(Request::CopyFiles { paths, cut }),
            Effect::ReadClipboardFiles => Ok(Request::PasteFiles),
            Effect::ForgetCut { paths } => Ok(Request::ForgetCut { paths }),
            other => Err(other),
        }
    }

    /// The answer for a request that was never put to the system.
    fn refused(&self, why: &Unstarted) -> Event {
        match self {
            Request::Shell { verb, path } => {
                Event::ShellDone { verb: *verb, path: path.clone(), result: Err(why.shell()) }
            }
            Request::Copy(_) => Event::Copied(Err(why.clipboard())),
            Request::Paste => Event::Clipboard(Err(why.clipboard())),
            Request::Trash { id, .. } => Event::Trashed { id: *id, result: Err(why.trash()) },
            Request::CopyFiles { paths, cut } => {
                Event::FilesCopied { count: paths.len(), cut: *cut, result: Err(why.clipboard()) }
            }
            Request::PasteFiles => Event::ClipboardFiles(Err(why.clipboard())),
            Request::ForgetCut { .. } => Event::CutForgotten(Err(why.clipboard())),
        }
    }

    /// Put the request to the system and describe how it went.
    fn perform(self, system: &dyn System) -> Event {
        match self {
            Request::Shell { verb, path } => {
                let result = guarded(|| system.shell(verb, &path))
                    .unwrap_or_else(|message| Err(ShellError::Panicked { message }));
                Event::ShellDone { verb, path, result }
            }
            Request::Copy(text) => Event::Copied(
                guarded(|| system.clipboard_set(&text))
                    .unwrap_or_else(|message| Err(ClipboardError::Panicked { message })),
            ),
            Request::Paste => Event::Clipboard(
                guarded(|| system.clipboard_get())
                    .unwrap_or_else(|message| Err(ClipboardError::Panicked { message })),
            ),
            Request::Trash { id, paths } => {
                // How far a call that fell over had got is not known, and the
                // answer says so: `Panicked` is the one failure after which
                // the application looks at the folder again.
                let result = guarded(|| system.trash(&paths))
                    .unwrap_or_else(|message| Err(TrashError::Panicked { message }));
                Event::Trashed { id, result }
            }
            Request::CopyFiles { paths, cut } => {
                let result = guarded(|| system.clipboard_set_files(&paths, cut))
                    .unwrap_or_else(|message| Err(ClipboardError::Panicked { message }));
                Event::FilesCopied { count: paths.len(), cut, result }
            }
            Request::PasteFiles => Event::ClipboardFiles(
                guarded(|| system.clipboard_get_files())
                    .unwrap_or_else(|message| Err(ClipboardError::Panicked { message })),
            ),
            Request::ForgetCut { paths } => Event::CutForgotten(
                guarded(|| system.clipboard_forget(&paths))
                    .unwrap_or_else(|message| Err(ClipboardError::Panicked { message })),
            ),
        }
    }
}

/// Counts one request as in progress for as long as it lives. Dropping it —
/// however the thread ends — gives the slot back.
struct Slot(Arc<AtomicUsize>);

impl Drop for Slot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

impl Platform {
    /// A runner for the system this build is running on.
    pub fn new(wake: Wake) -> Platform {
        Platform::with_system(Arc::new(Native), wake)
    }

    /// A runner for a given system. Tests pass a stand-in.
    pub fn with_system(system: Arc<dyn System>, wake: Wake) -> Platform {
        let (tx, rx) = channel();
        Platform { system, tx, rx, wake, in_flight: Arc::new(AtomicUsize::new(0)) }
    }

    /// Requests currently in progress, including any that are stuck.
    pub fn in_flight(&self) -> usize {
        self.in_flight.load(Ordering::SeqCst)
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

impl Backend for Platform {
    fn name(&self) -> &'static str {
        "shell"
    }

    /// Start `effect` if it is one this crate performs: a shell verb, a
    /// clipboard operation or a move to the Recycle Bin. Anything else is
    /// handed back.
    fn submit(&mut self, effect: Effect) -> Option<Effect> {
        let request = match Request::from_effect(effect) {
            Ok(request) => request,
            Err(other) => return Some(other),
        };

        let in_flight = self.in_flight();
        if in_flight >= MAX_IN_FLIGHT {
            self.answer(request.refused(&Unstarted::Overloaded(in_flight)));
            return None;
        }

        // Prepared now, because the request moves into the thread.
        let no_thread = request.refused(&Unstarted::NoThread);
        self.in_flight.fetch_add(1, Ordering::SeqCst);
        let slot = Slot(Arc::clone(&self.in_flight));
        let system = Arc::clone(&self.system);
        let tx = self.tx.clone();
        let wake = Arc::clone(&self.wake);
        let spawned = thread::Builder::new().name("sift-shell".to_string()).spawn(move || {
            let event = request.perform(system.as_ref());
            // Released before the answer is sent, so that whoever receives the
            // answer already sees the slot as free.
            drop(slot);
            // A closed channel means the application is shutting down and nobody
            // is waiting; there is nothing to report to.
            if tx.send(event).is_ok() {
                wake();
            }
        });
        // If the thread could not be created, the closure — and the slot inside
        // it — was dropped by the failed spawn, so the count is already right.
        if spawned.is_err() {
            self.answer(no_thread);
        }
        None
    }

    /// The next finished result, if one is waiting. Never blocks.
    fn poll(&mut self) -> Option<Event> {
        self.rx.try_recv().ok()
    }
}
