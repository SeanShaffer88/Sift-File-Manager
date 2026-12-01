//! Listing a directory with the standard library.

use sift_core::entry::{Entry, Kind, Listing};
use sift_core::ports::{Cancel, ScanError, Scanner};
use std::fs::{self, DirEntry, Metadata};
use std::io;
use std::path::Path;
use std::time::UNIX_EPOCH;

/// How many entries are read between looks at the cancel flag.
const CANCEL_EVERY: usize = 256;

/// The real scanner: `read_dir` plus one metadata call per entry.
///
/// On Windows the metadata arrives with the directory enumeration itself, so sizes
/// and times cost nothing extra. Elsewhere it is one `lstat` per entry.
#[derive(Debug, Clone, Copy, Default)]
pub struct StdScanner;

fn modified_ms(md: &Metadata) -> Option<i64> {
    let t = md.modified().ok()?;
    // A time before 1970 is reported as unknown rather than as a negative age.
    let since = t.duration_since(UNIX_EPOCH).ok()?;
    i64::try_from(since.as_millis()).ok()
}

#[cfg(windows)]
fn is_hidden(_name: &str, md: &Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_HIDDEN: u32 = 0x2;
    md.file_attributes() & FILE_ATTRIBUTE_HIDDEN != 0
}

#[cfg(not(windows))]
fn is_hidden(name: &str, _md: &Metadata) -> bool {
    name.starts_with('.')
}

/// Describe one directory entry, or `None` if the system will not say what it is.
fn describe(item: &DirEntry) -> Option<Entry> {
    let file_type = item.file_type().ok()?;
    // The entry's own metadata: for a link, the link's. On Windows this was
    // already fetched by the enumeration and costs nothing.
    let own = item.metadata().ok()?;
    // A link is shown as what it points at, so a linked folder can be entered.
    // A link to nothing is still an entry — it exists and can be deleted — so it
    // is listed as "other" rather than dropped.
    let (md, dangling) = if file_type.is_symlink() {
        match fs::metadata(item.path()) {
            Ok(target) => (target, false),
            Err(_) => (own.clone(), true),
        }
    } else {
        (own.clone(), false)
    };

    let os_name = item.file_name();
    let display = os_name.to_string_lossy();
    let modified = modified_ms(&md);
    // Whether it is hidden is a property of the entry itself, not of whatever a
    // link happens to point at.
    let hidden = is_hidden(&display, &own);
    let entry = if dangling {
        Entry::with_kind(&display, Kind::Other, None, modified)
    } else if md.is_dir() {
        Entry::dir(&display, modified)
    } else if md.is_file() {
        Entry::file(&display, Some(md.len()), modified)
    } else {
        // Sockets, pipes, devices: present, but not something with a size to show.
        Entry::with_kind(&display, Kind::Other, None, modified)
    };
    Some(entry.with_hidden(hidden).named_by_os(os_name))
}

fn classify(dir: &Path, e: &io::Error) -> ScanError {
    match ScanError::from_io(dir, e) {
        // Some systems report "not a directory" under a generic kind. Asking
        // costs one call on a path that has already failed.
        ScanError::Io { .. } if dir.is_file() => ScanError::NotADirectory { path: dir.to_path_buf() },
        other => other,
    }
}

impl Scanner for StdScanner {
    fn scan(&self, dir: &Path, cancel: &Cancel) -> Result<Listing, ScanError> {
        if cancel.is_cancelled() {
            return Err(ScanError::Cancelled);
        }
        let reader = fs::read_dir(dir).map_err(|e| classify(dir, &e))?;
        let mut entries = Vec::new();
        let mut unreadable = 0usize;
        for (i, item) in reader.enumerate() {
            if i % CANCEL_EVERY == CANCEL_EVERY - 1 && cancel.is_cancelled() {
                return Err(ScanError::Cancelled);
            }
            match item.ok().as_ref().and_then(describe) {
                Some(entry) => entries.push(entry),
                // Counted, not dropped: the status bar says the listing has gaps.
                None => unreadable += 1,
            }
        }
        Ok(Listing { dir: dir.to_path_buf(), entries, unreadable })
    }
}
