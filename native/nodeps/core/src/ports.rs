//! The interfaces the core is plugged into, and the errors that cross them.
//!
//! The core never touches a disk, a shell or a clipboard. It states what it needs
//! as a trait or an effect, and something outside — `sift-fs`, `sift-platform` —
//! provides it. Each boundary has its own error type with variants a caller can
//! act on, and each variant's message says what happened and to which path.

use crate::entry::Listing;
use std::fmt;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

/// A flag a long operation checks so it can stop early when nobody wants its
/// result any more — for instance when the user has already navigated elsewhere.
#[derive(Debug, Clone, Default)]
pub struct Cancel(Arc<AtomicBool>);

impl Cancel {
    pub fn new() -> Cancel {
        Cancel::default()
    }

    pub fn cancel(&self) {
        self.0.store(true, Ordering::Relaxed);
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

/// Something that can list a directory. The real one reads the disk; tests use an
/// in-memory tree. Implementations are called from worker threads.
pub trait Scanner: Send + Sync {
    fn scan(&self, dir: &Path, cancel: &Cancel) -> Result<Listing, ScanError>;
}

/// Why a directory could not be listed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScanError {
    NotFound { path: PathBuf },
    NotADirectory { path: PathBuf },
    AccessDenied { path: PathBuf },
    /// The scan was abandoned because a newer request replaced it.
    Cancelled,
    /// Too many scans are already running — typically a volume that has stopped
    /// answering. The request was refused rather than queued behind them.
    Busy { in_flight: usize },
    /// Any other operating-system failure, with its kind kept so callers can still
    /// branch on it.
    Io { path: PathBuf, kind: io::ErrorKind, message: String },
    /// The scanner itself failed. Reported instead of taking the application down.
    Panicked { path: PathBuf, message: String },
}

impl ScanError {
    /// Classify an operating-system error for `path`.
    pub fn from_io(path: &Path, e: &io::Error) -> ScanError {
        let path = path.to_path_buf();
        match e.kind() {
            io::ErrorKind::NotFound => ScanError::NotFound { path },
            io::ErrorKind::PermissionDenied => ScanError::AccessDenied { path },
            io::ErrorKind::NotADirectory => ScanError::NotADirectory { path },
            kind => ScanError::Io { path, kind, message: e.to_string() },
        }
    }

    /// What the user can do about it, when there is something.
    pub fn hint(&self) -> &'static str {
        match self {
            ScanError::NotFound { .. } => "It may have been moved or deleted. Go up, or refresh.",
            ScanError::NotADirectory { .. } => "That path is a file. Open it instead.",
            ScanError::AccessDenied { .. } => "You do not have permission to list this folder.",
            ScanError::Cancelled => "",
            ScanError::Busy { .. } => "A drive is not responding. Wait for it, or go elsewhere.",
            ScanError::Io { .. } => "The drive reported an error. Refresh to try again.",
            ScanError::Panicked { .. } => "This is a bug in Sift. The rest of the app is unaffected.",
        }
    }
}

impl fmt::Display for ScanError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ScanError::NotFound { path } => write!(f, "{} does not exist", path.display()),
            ScanError::NotADirectory { path } => write!(f, "{} is not a folder", path.display()),
            ScanError::AccessDenied { path } => write!(f, "access denied: {}", path.display()),
            ScanError::Cancelled => write!(f, "cancelled"),
            ScanError::Busy { in_flight } => {
                write!(f, "{in_flight} folder scans are still running")
            }
            ScanError::Io { path, message, .. } => write!(f, "{}: {message}", path.display()),
            ScanError::Panicked { path, message } => {
                write!(f, "internal error while reading {}: {message}", path.display())
            }
        }
    }
}

impl std::error::Error for ScanError {}

/// What the shell was asked to do with a path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShellVerb {
    /// The default action: what double-clicking does in Explorer.
    Open,
    /// Show the item selected in an Explorer window.
    Reveal,
}

impl ShellVerb {
    pub fn label(self) -> &'static str {
        match self {
            ShellVerb::Open => "open",
            ShellVerb::Reveal => "show in Explorer",
        }
    }
}

/// An operating-system error code, the way that kind of code is usually written:
/// small Win32 codes in decimal, `HRESULT`s (negative as an `i32`) in hex.
fn os_code(code: i32) -> String {
    if code < 0 {
        format!("{:#010X}", code as u32)
    } else {
        code.to_string()
    }
}

/// Why the shell refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShellError {
    NotFound,
    AccessDenied,
    /// No application is registered for this kind of file.
    NoAssociation,
    /// The path cannot be passed to the shell (for example it contains a NUL).
    InvalidPath,
    /// This build has no shell integration for the platform it is running on.
    Unsupported,
    /// Nothing that performs shell verbs is attached to the application. A
    /// wiring mistake, not something the user did.
    NotAttached,
    /// The worker that performs shell calls could not be started.
    WorkerGone,
    /// Too many earlier requests are still waiting on the system — on a network
    /// path that has stopped answering, typically — so this one was not started.
    Overloaded { in_flight: usize },
    /// The call failed inside Sift itself. A bug, reported rather than swallowed.
    Panicked { message: String },
    /// Any other failure, with the code the operating system returned.
    Os { code: i32 },
}

impl fmt::Display for ShellError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ShellError::NotFound => write!(f, "the item no longer exists"),
            ShellError::AccessDenied => write!(f, "access denied"),
            ShellError::NoAssociation => write!(f, "no application is associated with this file type"),
            ShellError::InvalidPath => write!(f, "the path cannot be passed to the shell"),
            ShellError::Unsupported => write!(f, "shell integration is only available on Windows"),
            ShellError::NotAttached => write!(f, "no shell backend is attached"),
            ShellError::WorkerGone => write!(f, "the shell worker could not be started"),
            ShellError::Overloaded { in_flight } => {
                write!(f, "{in_flight} earlier requests are still waiting on the system")
            }
            ShellError::Panicked { message } => write!(f, "internal error: {message}"),
            ShellError::Os { code } => write!(f, "the shell reported error {}", os_code(*code)),
        }
    }
}

impl std::error::Error for ShellError {}

/// Why the clipboard could not be used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClipboardError {
    /// Another program holds the clipboard open; trying again usually works.
    Busy,
    /// The clipboard holds something that is not text.
    NotText,
    /// The text cannot be stored (for example it is too large to allocate).
    TooLarge,
    /// This build has no clipboard access for the platform it is running on.
    Unsupported,
    /// Nothing that performs clipboard operations is attached to the application.
    NotAttached,
    /// The worker that performs clipboard calls could not be started.
    WorkerGone,
    /// Too many earlier requests are still waiting on the system.
    Overloaded { in_flight: usize },
    /// The call failed inside Sift itself. A bug, reported rather than swallowed.
    Panicked { message: String },
    /// Any other failure, with the code the operating system returned.
    Os { code: i32 },
}

impl fmt::Display for ClipboardError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ClipboardError::Busy => write!(f, "the clipboard is in use by another program"),
            ClipboardError::NotText => write!(f, "the clipboard does not hold text"),
            ClipboardError::TooLarge => write!(f, "the text is too large for the clipboard"),
            ClipboardError::Unsupported => write!(f, "the clipboard is only available on Windows"),
            ClipboardError::NotAttached => write!(f, "no clipboard backend is attached"),
            ClipboardError::WorkerGone => write!(f, "the clipboard worker could not be started"),
            ClipboardError::Overloaded { in_flight } => {
                write!(f, "{in_flight} earlier requests are still waiting on the system")
            }
            ClipboardError::Panicked { message } => write!(f, "internal error: {message}"),
            ClipboardError::Os { code } => write!(f, "the clipboard reported error {}", os_code(*code)),
        }
    }
}

impl std::error::Error for ClipboardError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn io_errors_are_classified_by_kind_not_by_message() {
        let p = Path::new("/x/y");
        let nf = io::Error::new(io::ErrorKind::NotFound, "gone");
        assert_eq!(ScanError::from_io(p, &nf), ScanError::NotFound { path: p.to_path_buf() });
        let denied = io::Error::new(io::ErrorKind::PermissionDenied, "no");
        assert_eq!(ScanError::from_io(p, &denied), ScanError::AccessDenied { path: p.to_path_buf() });
        let nd = io::Error::new(io::ErrorKind::NotADirectory, "file");
        assert_eq!(ScanError::from_io(p, &nd), ScanError::NotADirectory { path: p.to_path_buf() });
        let other = io::Error::new(io::ErrorKind::TimedOut, "slow share");
        match ScanError::from_io(p, &other) {
            ScanError::Io { kind, message, .. } => {
                assert_eq!(kind, io::ErrorKind::TimedOut);
                assert!(message.contains("slow share"));
            }
            e => panic!("expected Io, got {e:?}"),
        }
    }

    #[test]
    fn every_error_names_the_path_and_most_offer_a_next_step() {
        let p = PathBuf::from("/data/projects");
        let all = [
            ScanError::NotFound { path: p.clone() },
            ScanError::NotADirectory { path: p.clone() },
            ScanError::AccessDenied { path: p.clone() },
            ScanError::Io { path: p.clone(), kind: io::ErrorKind::TimedOut, message: "t".into() },
            ScanError::Panicked { path: p.clone(), message: "boom".into() },
        ];
        for e in all {
            assert!(e.to_string().contains("/data/projects"), "{e} does not name the path");
            assert!(!e.hint().is_empty());
        }
        assert_eq!(ScanError::Cancelled.hint(), "");
        assert!(ScanError::Busy { in_flight: 16 }.to_string().contains("16"));
    }

    #[test]
    fn os_codes_are_printed_the_way_each_kind_is_usually_written() {
        // A Win32 code: decimal, as in "error 5".
        assert_eq!(ShellError::Os { code: 1223 }.to_string(), "the shell reported error 1223");
        // An HRESULT: hex. As a signed decimal it would read -2147467259.
        let e_fail = i32::from_ne_bytes(0x8000_4005u32.to_ne_bytes());
        assert_eq!(ShellError::Os { code: e_fail }.to_string(), "the shell reported error 0x80004005");
        assert_eq!(ClipboardError::Os { code: e_fail }.to_string(), "the clipboard reported error 0x80004005");
        assert_eq!(ClipboardError::Os { code: 0 }.to_string(), "the clipboard reported error 0");
    }

    #[test]
    fn internal_failures_carry_what_went_wrong() {
        let e = ShellError::Panicked { message: "index out of bounds".into() };
        assert_eq!(e.to_string(), "internal error: index out of bounds");
        let e = ClipboardError::Overloaded { in_flight: 16 };
        assert_eq!(e.to_string(), "16 earlier requests are still waiting on the system");
    }

    #[test]
    fn a_cancel_flag_is_shared_between_clones() {
        let a = Cancel::new();
        let b = a.clone();
        assert!(!b.is_cancelled());
        a.cancel();
        assert!(b.is_cancelled());
    }
}
