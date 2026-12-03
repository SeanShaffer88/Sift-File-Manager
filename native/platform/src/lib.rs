//! Sift's platform adapter.
//!
//! The application core describes what it wants from the operating system as
//! effects — open this, reveal that, copy this text, read the clipboard, move
//! these to the Recycle Bin. This
//! crate carries those out and reports back with events. It is the only place in
//! the repository where `unsafe` is permitted, and inside this crate it is
//! permitted in exactly one module, `win32`, which the attribute below enforces:
//! an `unsafe` block anywhere else is a compile error, not a review comment.
//!
//! | Module    | Owns                                                               |
//! |-----------|--------------------------------------------------------------------|
//! | `win32`   | every foreign call, each wrapped in a safe function                |
//! | `other`   | the same functions on other systems, reporting "unsupported"       |
//! | `runner`  | [`Platform`]: the core's `Backend` for shell, clipboard and Recycle Bin effects |
//! | `watcher` | [`Watcher`]: the core's `Backend` for watching the folder on screen |
//! | `desktop` | a dialog to ask a question in                                       |
//!
//! Shell calls block — on a network path, for as long as the network takes — so
//! none of them run on the calling thread.

#![deny(unsafe_code)]

pub mod desktop;
mod runner;
pub mod watcher;

#[cfg(windows)]
#[allow(unsafe_code)]
mod win32;
#[cfg(windows)]
use win32 as sys;

#[cfg(not(windows))]
mod other;
#[cfg(not(windows))]
use other as sys;

pub use runner::{Platform, MAX_IN_FLIGHT};
pub use watcher::{Timing, WaitOutcome, WatchHandle, WatchSystem, Watcher};

use sift_core::ports::{Cancel, ClipboardError, ClipboardFiles, ShellError, ShellVerb, TrashError, Trashed, WatchError};
use sift_core::state::Place;
use std::io;
use std::path::{Path, PathBuf};

/// The operating-system calls the runner makes.
///
/// [`Native`] is the real one. The trait exists so that the runner's own
/// behaviour — one thread per request, a limit on how many may be stuck, a panic
/// reported instead of lost — can be tested on any machine, with a stand-in that
/// hangs or fails on demand.
pub trait System: Send + Sync + 'static {
    /// Ask the shell to act on a path. Blocks until the shell has taken the request.
    fn shell(&self, verb: ShellVerb, path: &Path) -> Result<(), ShellError>;

    /// Put text on the clipboard.
    fn clipboard_set(&self, text: &str) -> Result<(), ClipboardError>;

    /// The clipboard's text.
    fn clipboard_get(&self) -> Result<String, ClipboardError>;

    /// Move `paths` to the Recycle Bin. Blocks until the system has finished.
    ///
    /// Nothing is ever deleted outright by this: what the Recycle Bin cannot
    /// take is left where it is and named in the answer. `Err` means the
    /// request was never put to the system and nothing has changed.
    fn trash(&self, paths: &[PathBuf]) -> Result<Trashed, TrashError>;

    /// Put a list of files on the clipboard, the way Explorer does, to be
    /// copied — or with `cut`, moved — by whoever pastes them.
    fn clipboard_set_files(&self, paths: &[PathBuf], cut: bool) -> Result<(), ClipboardError>;

    /// The clipboard's list of files. A clipboard that holds none is an empty
    /// list, not an error.
    fn clipboard_get_files(&self) -> Result<ClipboardFiles, ClipboardError>;

    /// Empty the clipboard, if what it holds is exactly `paths`, cut. They
    /// have been moved, and a second paste would only find them gone.
    /// Anything else on the clipboard is left alone.
    fn clipboard_forget(&self, paths: &[PathBuf]) -> Result<(), ClipboardError>;
}

/// The system this build is running on: Win32 on Windows, and elsewhere a
/// stand-in whose every call reports that it is unsupported.
#[derive(Debug, Clone, Copy, Default)]
pub struct Native;

impl System for Native {
    fn shell(&self, verb: ShellVerb, path: &Path) -> Result<(), ShellError> {
        sys::shell(verb, path)
    }

    fn clipboard_set(&self, text: &str) -> Result<(), ClipboardError> {
        sys::clipboard_set(text)
    }

    fn clipboard_get(&self) -> Result<String, ClipboardError> {
        sys::clipboard_get()
    }

    fn trash(&self, paths: &[PathBuf]) -> Result<Trashed, TrashError> {
        sys::trash(paths)
    }

    fn clipboard_set_files(&self, paths: &[PathBuf], cut: bool) -> Result<(), ClipboardError> {
        sys::clipboard_set_files(paths, cut)
    }

    fn clipboard_get_files(&self) -> Result<ClipboardFiles, ClipboardError> {
        sys::clipboard_get_files()
    }

    fn clipboard_forget(&self, paths: &[PathBuf]) -> Result<(), ClipboardError> {
        sys::clipboard_forget(paths)
    }
}

impl WatchSystem for Native {
    fn open(&self, dir: &Path, stop: Cancel) -> Result<Box<dyn WatchHandle>, WatchError> {
        sys::open_watch(dir, stop)
    }
}

/// Rename `from` to `to` without replacing anything, as one call to the
/// system: it fails with [`io::ErrorKind::AlreadyExists`] if `to` is there and
/// with [`io::ErrorKind::CrossesDevices`] if the two are on different drives.
///
/// This is the rename the file operations are given on Windows. The standard
/// library's replaces a file that is in the way, and looking first leaves a
/// moment in which one can appear; here the system refuses, and there is no
/// such moment. On other systems it reports that it is unsupported.
pub fn rename_no_replace(from: &Path, to: &Path) -> io::Result<()> {
    sys::rename_no_replace(from, to)
}

/// The places worth a sidebar entry on this machine: the user's folders that
/// exist, then the drives. Touches the disk, so call it before the window opens
/// or from a worker — not from the frame loop.
pub fn places() -> Vec<Place> {
    sys::places()
}

/// The folders the system keeps track of by where they are: on Windows, the
/// user's own folder, Desktop, Documents, Pictures and the rest of what it
/// calls known folders. Moving one without telling the system leaves it
/// looking where the folder was, so the application is told which they are
/// (`Event::KnownFolders`) and does not move them by dragging. Asks the
/// system, so call it before the window opens.
pub fn fixed_folders() -> Vec<PathBuf> {
    sys::fixed_folders()
}

/// Connect this process's output to the terminal it was started from, if there
/// is one.
///
/// A Windows program is either a console program — which gets a console window
/// whether it wants one or not — or a windowed one, which gets no output streams
/// at all. Sift is windowed, so that double-clicking it does not open a black box
/// beside the window; this is what lets `sift --dump` and `sift --help` still
/// print when run from a terminal. Returns whether a terminal was attached.
/// Output that was redirected to a file or a pipe works either way.
///
/// On other systems there is nothing to do and it reports `false`.
pub fn attach_parent_console() -> bool {
    sys::attach_parent_console()
}

/// Whether what this process prints has anywhere to go: a terminal, a file, a
/// pipe.
///
/// Started from the Start menu or by a double click, a windowed program has
/// none of them, and a message it prints is read by nobody. That is when a
/// failure has to be said in a window instead. Call it after
/// [`attach_parent_console`]. On other systems a program always has its
/// streams, and this reports `true`.
pub fn output_is_connected() -> bool {
    sys::output_is_connected()
}

/// Whether paths compare without regard to case here.
pub fn case_insensitive_paths() -> bool {
    cfg!(windows)
}
