//! File operations: what can be asked for, what names things get, and what
//! comes back.
//!
//! Nothing here touches a disk. A [`Request`] is data; `sift-fs` carries it out
//! on a worker and answers with [`Progress`] along the way and one [`Outcome`]
//! at the end. What is decided here is the part that can be decided without
//! looking: whether a name may be used at all, and what a newcomer is called
//! when its name is taken.
//!
//! Two rules hold for every operation, and the executor is written to them:
//!
//! * **Nothing is ever replaced.** A copy or a move that meets its own name at
//!   the destination takes another one ([`candidate`]); a rename onto a name
//!   that is taken is refused. There is no path through this module that ends
//!   with a file overwritten.
//! * **Nothing is deleted outright.** Deleting is a request to the operating
//!   system's Recycle Bin and is not in this module at all; the only thing an
//!   operation here removes is the original of something it has moved, after
//!   the copy is known to be complete.

use std::fmt;
use std::io;
use std::path::{Path, PathBuf};

// ---- names -----------------------------------------------------------------------

/// Which system's rules a name has to satisfy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NameRules {
    Windows,
    Unix,
}

impl NameRules {
    /// The rules of the system this was built for.
    pub fn host() -> NameRules {
        if cfg!(windows) {
            NameRules::Windows
        } else {
            NameRules::Unix
        }
    }
}

/// Why a name cannot be given to a file or a folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NameError {
    Empty,
    /// `.` and `..` already mean something.
    Dots,
    /// It contains a character that separates folders in a path.
    Separator(char),
    /// It contains a character Windows does not allow in a name.
    Forbidden(char),
    /// It contains a control character.
    Control,
    /// Windows drops a dot or a space at the end of a name without saying so,
    /// which would make the file something other than what was typed.
    TrailingDot,
    TrailingSpace,
    /// A name Windows reserves for a device: `NUL`, `COM1`, and so on.
    Device(String),
    TooLong,
}

impl fmt::Display for NameError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NameError::Empty => write!(f, "a name cannot be empty"),
            NameError::Dots => write!(f, "that name means a folder already"),
            NameError::Separator(c) => write!(f, "a name cannot contain {c}"),
            NameError::Forbidden(c) => write!(f, "Windows does not allow {c} in a name"),
            NameError::Control => write!(f, "a name cannot contain control characters"),
            NameError::TrailingDot => write!(f, "a name cannot end with a dot"),
            NameError::TrailingSpace => write!(f, "a name cannot end with a space"),
            NameError::Device(name) => write!(f, "{name} is reserved by Windows for a device"),
            NameError::TooLong => write!(f, "that name is too long"),
        }
    }
}

/// The longest name a folder may hold: 255 UTF-16 units on Windows, 255 bytes
/// elsewhere.
const MAX_NAME: usize = 255;

fn is_device(name: &str) -> bool {
    // The part before the first dot decides: `NUL.txt` is the device too.
    let base = name.split('.').next().unwrap_or("").trim_end_matches(' ');
    let upper = base.to_ascii_uppercase();
    if matches!(upper.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$") {
        return true;
    }
    let (word, digit) = upper.split_at(upper.len().min(3));
    matches!(word, "COM" | "LPT") && digit.len() == 1 && digit.as_bytes()[0].is_ascii_digit()
}

/// Whether `name` can be the name of a file or a folder under `rules`.
///
/// This is about the name alone. Whether something else already has it is a
/// question for the disk, asked when the operation runs.
pub fn check_name(name: &str, rules: NameRules) -> Result<(), NameError> {
    if name.is_empty() {
        return Err(NameError::Empty);
    }
    if name == "." || name == ".." {
        return Err(NameError::Dots);
    }
    match rules {
        NameRules::Unix => {
            if name.contains('/') {
                return Err(NameError::Separator('/'));
            }
            if name.contains('\0') {
                return Err(NameError::Control);
            }
            if name.len() > MAX_NAME {
                return Err(NameError::TooLong);
            }
        }
        NameRules::Windows => {
            for c in name.chars() {
                match c {
                    '/' | '\\' => return Err(NameError::Separator(c)),
                    '<' | '>' | ':' | '"' | '|' | '?' | '*' => return Err(NameError::Forbidden(c)),
                    c if (c as u32) < 0x20 => return Err(NameError::Control),
                    _ => {}
                }
            }
            if name.ends_with('.') {
                return Err(NameError::TrailingDot);
            }
            if name.ends_with(' ') {
                return Err(NameError::TrailingSpace);
            }
            if is_device(name) {
                return Err(NameError::Device(name.split('.').next().unwrap_or(name).to_string()));
            }
            if name.encode_utf16().count() > MAX_NAME {
                return Err(NameError::TooLong);
            }
        }
    }
    Ok(())
}

/// Whether Windows, handed a path that ends in `name`, would act on something
/// else.
///
/// It drops a dot or a space from the end of a name without a word, and takes
/// a device's name for the device. Windows' own tools cannot make such names,
/// but other systems can and do, and a folder may hold `report` and `report.`
/// side by side. Asked to rename, move or delete the second, Windows would do
/// it to the first. So on Windows nothing is done to a name like this at all:
/// it is refused, and said.
pub fn misread_by_windows(name: &str) -> bool {
    name.ends_with('.') || name.ends_with(' ') || is_device(name)
}

/// How many bytes of `name` come before its extension. A folder has no
/// extension, and neither does a name that is nothing but one (`.gitignore`).
///
/// This is where a rename puts its selection, and where ` (2)` goes.
pub fn stem_len(name: &str, is_dir: bool) -> usize {
    if is_dir {
        return name.len();
    }
    match name.rfind('.') {
        Some(i) if i > 0 => i,
        _ => name.len(),
    }
}

/// `name` with ` (n)` before its extension: `report (2).pdf`.
pub fn numbered(name: &str, is_dir: bool, n: usize) -> String {
    let (stem, ext) = name.split_at(stem_len(name, is_dir));
    format!("{stem} ({n}){ext}")
}

/// The name of the `n`th copy made beside the original: `report - Copy.pdf`,
/// then `report - Copy (2).pdf`.
pub fn copy_of(name: &str, is_dir: bool, n: usize) -> String {
    let (stem, ext) = name.split_at(stem_len(name, is_dir));
    if n <= 1 {
        format!("{stem} - Copy{ext}")
    } else {
        format!("{stem} - Copy ({n}){ext}")
    }
}

/// The name to try on the `attempt`th go (from 0) for something called `name`
/// arriving in a folder.
///
/// `beside_itself` is a copy made in the folder the original is in: it can
/// never keep its name, so it starts at `- Copy`. Anything else keeps its name
/// if it can and is numbered if it cannot. Either way the sequence never
/// repeats, so trying names in order always ends.
pub fn candidate(name: &str, is_dir: bool, beside_itself: bool, attempt: usize) -> String {
    match (beside_itself, attempt) {
        (true, n) => copy_of(name, is_dir, n + 1),
        (false, 0) => name.to_string(),
        (false, n) => numbered(name, is_dir, n + 1),
    }
}

/// How many names are tried before giving up on finding a free one.
pub const MAX_NAME_ATTEMPTS: usize = 10_000;

// ---- requests --------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransferKind {
    Copy,
    Move,
}

/// One file operation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Request {
    /// Make a folder in `dir` called `name`, or `name (2)` and so on if that is
    /// taken.
    NewFolder { dir: PathBuf, name: String },
    /// Give `path` the name `to`, in the folder it is in. Refused if something
    /// else there has that name.
    Rename { path: PathBuf, to: String },
    /// Put `sources` into the folder `dest`.
    Transfer { kind: TransferKind, sources: Vec<PathBuf>, dest: PathBuf },
}

/// How far a running operation has got. Counts are of everything inside what
/// was asked for — files, folders and links — not only of the items named.
///
/// `bytes_total` is zero when it is not known, which is the case for a move
/// until it turns out to cross to another drive.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Progress {
    pub items_done: u64,
    pub items_total: u64,
    pub bytes_done: u64,
    pub bytes_total: u64,
}

/// Why part of an operation failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OpError {
    NotFound { path: PathBuf },
    AccessDenied { path: PathBuf },
    /// Something already has that name, and nothing is ever replaced.
    Exists { path: PathBuf },
    /// The destination is the folder being copied or moved, or is inside it.
    IntoItself { path: PathBuf },
    BadName { name: String, why: NameError },
    /// The drive is full.
    NoSpace { path: PathBuf },
    /// A kind of thing that cannot be copied as a file: a socket, a device.
    NotAFile { path: PathBuf },
    /// It was copied, but the original could not then be removed, so it is
    /// now in both places.
    OriginalKept { path: PathBuf, message: String },
    /// No free name was found for it after [`MAX_NAME_ATTEMPTS`] tries.
    NoFreeName { path: PathBuf },
    /// Its name is one Windows would take for another
    /// ([`misread_by_windows`]), so nothing was done to it.
    Unaddressable { path: PathBuf },
    /// Any other operating-system failure, with its kind kept.
    Io { path: PathBuf, kind: io::ErrorKind, message: String },
    /// Nothing that performs file operations is attached to the application.
    NotAttached,
    /// The worker for the operation could not be started.
    WorkerGone,
    /// The operation failed inside Sift itself. Reported instead of lost.
    Panicked { message: String },
}

impl OpError {
    /// Classify an operating-system error about `path`.
    pub fn from_io(path: &Path, e: &io::Error) -> OpError {
        let path = path.to_path_buf();
        match e.kind() {
            io::ErrorKind::NotFound => OpError::NotFound { path },
            io::ErrorKind::PermissionDenied => OpError::AccessDenied { path },
            io::ErrorKind::AlreadyExists => OpError::Exists { path },
            io::ErrorKind::StorageFull => OpError::NoSpace { path },
            kind => OpError::Io { path, kind, message: e.to_string() },
        }
    }

    /// The path this is about, when it is about one.
    pub fn path(&self) -> Option<&Path> {
        match self {
            OpError::NotFound { path }
            | OpError::AccessDenied { path }
            | OpError::Exists { path }
            | OpError::IntoItself { path }
            | OpError::NoSpace { path }
            | OpError::NotAFile { path }
            | OpError::OriginalKept { path, .. }
            | OpError::NoFreeName { path }
            | OpError::Unaddressable { path }
            | OpError::Io { path, .. } => Some(path),
            OpError::BadName { .. } | OpError::NotAttached | OpError::WorkerGone | OpError::Panicked { .. } => None,
        }
    }

    /// What went wrong, without the path: the half of the message that goes
    /// after the item's name.
    pub fn reason(&self) -> String {
        match self {
            OpError::NotFound { .. } => "it no longer exists".to_string(),
            OpError::AccessDenied { .. } => "access denied".to_string(),
            OpError::Exists { .. } => "that name is already taken".to_string(),
            OpError::IntoItself { .. } => "the destination is inside it".to_string(),
            OpError::BadName { why, .. } => why.to_string(),
            OpError::NoSpace { .. } => "the drive is full".to_string(),
            OpError::NotAFile { .. } => "it is not a file, a folder or a link".to_string(),
            OpError::OriginalKept { message, .. } => {
                format!("it was copied, but the original could not be removed ({message})")
            }
            OpError::NoFreeName { .. } => "no free name could be found for it".to_string(),
            OpError::Unaddressable { .. } => {
                "Windows would take its name for another, so it was left alone".to_string()
            }
            OpError::Io { message, .. } => message.clone(),
            OpError::NotAttached => "nothing that performs file operations is attached".to_string(),
            OpError::WorkerGone => "the worker for it could not be started".to_string(),
            OpError::Panicked { message } => format!("internal error: {message}"),
        }
    }
}

impl fmt::Display for OpError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match (self, self.path()) {
            (OpError::BadName { name, why }, _) => write!(f, "{name:?}: {why}"),
            (_, Some(path)) => write!(f, "{}: {}", path.display(), self.reason()),
            (_, None) => write!(f, "{}", self.reason()),
        }
    }
}

impl std::error::Error for OpError {}

/// The most failures an [`Outcome`] describes in full. A folder of ten thousand
/// unreadable files should not come back as ten thousand messages.
pub const MAX_REPORTED_FAILURES: usize = 20;

/// How an operation ended.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Outcome {
    /// The named items that exist because of it, as full paths, in the order
    /// they were asked for: the new folder, the renamed file, each thing copied
    /// or moved in. These are what the list selects afterwards.
    pub created: Vec<PathBuf>,
    /// How many of those took another name because theirs was taken.
    pub renamed: usize,
    /// Named items left alone because there was nothing to do: moved to the
    /// folder they are already in, or renamed to the name they already have.
    pub untouched: usize,
    /// Everything that went wrong, counted, at any depth.
    pub failed: usize,
    /// The first [`MAX_REPORTED_FAILURES`] of them.
    pub failures: Vec<OpError>,
    /// Whether it was stopped before it finished.
    pub cancelled: bool,
}

impl Outcome {
    /// An operation that could not begin.
    pub fn refused(error: OpError) -> Outcome {
        let mut out = Outcome::default();
        out.fail(error);
        out
    }

    /// Record one failure.
    pub fn fail(&mut self, error: OpError) {
        self.failed += 1;
        if self.failures.len() < MAX_REPORTED_FAILURES {
            self.failures.push(error);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordinary_names_pass_under_both_sets_of_rules() {
        for name in ["a", "report.pdf", "New folder", ".gitignore", "archive.tar.gz", "日本語", " leading space", "a.b.c"] {
            for rules in [NameRules::Windows, NameRules::Unix] {
                assert_eq!(check_name(name, rules), Ok(()), "{name:?} under {rules:?}");
            }
        }
    }

    #[test]
    fn names_that_already_mean_something_are_refused_everywhere() {
        for rules in [NameRules::Windows, NameRules::Unix] {
            assert_eq!(check_name("", rules), Err(NameError::Empty));
            assert_eq!(check_name(".", rules), Err(NameError::Dots));
            assert_eq!(check_name("..", rules), Err(NameError::Dots));
            assert_eq!(check_name("a/b", rules), Err(NameError::Separator('/')));
            assert_eq!(check_name("a\0b", rules), Err(NameError::Control));
            assert_eq!(check_name(&"x".repeat(256), rules), Err(NameError::TooLong));
            assert_eq!(check_name(&"x".repeat(255), rules), Ok(()));
        }
    }

    #[test]
    fn windows_refuses_what_it_would_otherwise_change_or_misread() {
        let w = NameRules::Windows;
        assert_eq!(check_name("a\\b", w), Err(NameError::Separator('\\')));
        for c in ['<', '>', ':', '"', '|', '?', '*'] {
            assert_eq!(check_name(&format!("a{c}b"), w), Err(NameError::Forbidden(c)));
        }
        assert_eq!(check_name("tab\there", w), Err(NameError::Control));
        assert_eq!(check_name("notes.", w), Err(NameError::TrailingDot));
        assert_eq!(check_name("notes ", w), Err(NameError::TrailingSpace));
        for device in ["NUL", "nul", "con", "PRN", "aux", "COM1", "lpt9", "COM0", "NUL.txt", "con.tar.gz", "CONIN$"] {
            assert!(matches!(check_name(device, w), Err(NameError::Device(_))), "{device}");
        }
        for fine in ["null", "console", "COM10", "COM", "LPT", "com1x", "a.nul", "NULL.txt"] {
            assert_eq!(check_name(fine, w), Ok(()), "{fine}");
        }
        // 255 units, not 255 bytes: these are three bytes each.
        assert_eq!(check_name(&"日".repeat(255), w), Ok(()));
        assert_eq!(check_name(&"日".repeat(256), w), Err(NameError::TooLong));
    }

    #[test]
    fn names_windows_would_take_for_another_are_recognised() {
        for name in ["report.", "report ", "report. ", "a.txt.", "NUL", "nul.txt", "COM1", "aux", "..."] {
            assert!(misread_by_windows(name), "{name:?}");
        }
        for name in ["report", "report.txt", ".gitignore", " leading", "a.b", "null", "COM10", "日本語"] {
            assert!(!misread_by_windows(name), "{name:?}");
        }
        // Every such name is one that could not be given to a new file either.
        for name in ["report.", "report ", "NUL", "nul.txt"] {
            assert!(check_name(name, NameRules::Windows).is_err(), "{name:?}");
        }
        let e = OpError::Unaddressable { path: PathBuf::from("/w/report.") };
        assert_eq!(e.reason(), "Windows would take its name for another, so it was left alone");
        assert_eq!(e.path(), Some(Path::new("/w/report.")));
    }

    #[test]
    fn unix_allows_what_only_windows_minds() {
        let u = NameRules::Unix;
        for name in ["a\\b", "a:b", "what?", "star*", "notes.", "notes ", "NUL", "tab\there", "\"quoted\""] {
            assert_eq!(check_name(name, u), Ok(()), "{name:?}");
        }
        // And counts bytes.
        assert_eq!(check_name(&"日".repeat(85), u), Ok(()));
        assert_eq!(check_name(&"日".repeat(86), u), Err(NameError::TooLong));
    }

    #[test]
    fn the_extension_is_what_follows_the_last_dot_of_a_file() {
        assert_eq!(stem_len("report.pdf", false), 6);
        assert_eq!(stem_len("archive.tar.gz", false), 11);
        assert_eq!(stem_len("README", false), 6);
        assert_eq!(stem_len(".gitignore", false), 10, "a name that is all extension has none");
        assert_eq!(stem_len("v1.2", true), 4, "a folder has none either");
        assert_eq!(stem_len("日本.txt", false), 6, "bytes, on a character boundary");
    }

    #[test]
    fn a_taken_name_is_numbered_before_its_extension() {
        assert_eq!(numbered("report.pdf", false, 2), "report (2).pdf");
        assert_eq!(numbered("archive.tar.gz", false, 3), "archive.tar (3).gz");
        assert_eq!(numbered("New folder", true, 2), "New folder (2)");
        assert_eq!(numbered("v1.2", true, 2), "v1.2 (2)");
        assert_eq!(numbered(".gitignore", false, 2), ".gitignore (2)");
        assert_eq!(copy_of("report.pdf", false, 1), "report - Copy.pdf");
        assert_eq!(copy_of("report.pdf", false, 2), "report - Copy (2).pdf");
        assert_eq!(copy_of("Photos", true, 1), "Photos - Copy");
    }

    #[test]
    fn candidates_keep_the_name_if_they_can_and_never_repeat() {
        let arriving: Vec<String> = (0..4).map(|n| candidate("a.txt", false, false, n)).collect();
        assert_eq!(arriving, ["a.txt", "a (2).txt", "a (3).txt", "a (4).txt"]);
        let beside: Vec<String> = (0..3).map(|n| candidate("a.txt", false, true, n)).collect();
        assert_eq!(beside, ["a - Copy.txt", "a - Copy (2).txt", "a - Copy (3).txt"]);

        for beside_itself in [false, true] {
            let mut seen = std::collections::HashSet::new();
            for n in 0..500 {
                assert!(seen.insert(candidate("x.y", false, beside_itself, n)), "attempt {n} repeated a name");
            }
        }
    }

    #[test]
    fn every_generated_name_is_itself_a_valid_name() {
        for name in ["a.txt", "New folder", ".gitignore", "archive.tar.gz"] {
            for is_dir in [false, true] {
                for n in 0..5 {
                    for beside in [false, true] {
                        let made = candidate(name, is_dir, beside, n);
                        assert_eq!(check_name(&made, NameRules::Windows), Ok(()), "{made:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn errors_name_the_path_and_classify_what_the_system_said() {
        let p = Path::new("/w/a.txt");
        let denied = io::Error::from(io::ErrorKind::PermissionDenied);
        assert_eq!(OpError::from_io(p, &denied), OpError::AccessDenied { path: p.to_path_buf() });
        let taken = io::Error::from(io::ErrorKind::AlreadyExists);
        assert_eq!(OpError::from_io(p, &taken), OpError::Exists { path: p.to_path_buf() });
        let full = io::Error::from(io::ErrorKind::StorageFull);
        assert_eq!(OpError::from_io(p, &full), OpError::NoSpace { path: p.to_path_buf() });
        let other = io::Error::new(io::ErrorKind::InvalidData, "bad sector");
        let e = OpError::from_io(p, &other);
        assert!(matches!(&e, OpError::Io { kind: io::ErrorKind::InvalidData, .. }));
        assert_eq!(e.to_string(), "/w/a.txt: bad sector");
        assert_eq!(e.path(), Some(p));
        assert_eq!(OpError::AccessDenied { path: p.to_path_buf() }.to_string(), "/w/a.txt: access denied");
        let bad = OpError::BadName { name: "a/b".into(), why: NameError::Separator('/') };
        assert_eq!(bad.to_string(), "\"a/b\": a name cannot contain /");
        assert_eq!(bad.path(), None);
    }

    #[test]
    fn an_outcome_counts_every_failure_and_keeps_only_the_first_few() {
        let mut out = Outcome::default();
        for i in 0..(MAX_REPORTED_FAILURES + 30) {
            out.fail(OpError::NotFound { path: PathBuf::from(format!("/w/{i}")) });
        }
        assert_eq!(out.failed, MAX_REPORTED_FAILURES + 30);
        assert_eq!(out.failures.len(), MAX_REPORTED_FAILURES);
        assert_eq!(Outcome::refused(OpError::WorkerGone).failed, 1);
    }
}
