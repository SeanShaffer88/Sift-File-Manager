//! The platform functions on systems that are not Windows.
//!
//! Sift is a Windows file manager. It builds elsewhere so that everything except
//! this crate's `win32` module can be compiled and tested anywhere; on those
//! systems the shell and the clipboard say plainly that they are not available
//! rather than doing something approximate.

use crate::desktop::{Dialog, Reply, Shown};
use crate::watcher::WatchHandle;
use sift_core::ports::{Cancel, ClipboardError, ClipboardFiles, ShellError, ShellVerb, TrashError, Trashed, WatchError};
use sift_core::state::Place;
use std::io;
use std::path::{Path, PathBuf};

fn unsupported<T>() -> io::Result<T> {
    Err(io::Error::new(io::ErrorKind::Unsupported, "this is only available on Windows"))
}

pub fn open_watch(_dir: &Path, _stop: Cancel) -> Result<Box<dyn WatchHandle>, WatchError> {
    Err(WatchError::Unsupported)
}

pub fn dialog(_dialog: &Dialog<'_>) -> io::Result<(Reply, Shown)> {
    unsupported()
}

pub fn task_dialogs_available() -> bool {
    false
}

pub fn restrict_library_search() -> bool {
    false
}

pub fn shell(_verb: ShellVerb, _path: &Path) -> Result<(), ShellError> {
    Err(ShellError::Unsupported)
}

pub fn clipboard_set(_text: &str) -> Result<(), ClipboardError> {
    Err(ClipboardError::Unsupported)
}

pub fn clipboard_get() -> Result<String, ClipboardError> {
    Err(ClipboardError::Unsupported)
}

pub fn trash(_paths: &[PathBuf]) -> Result<Trashed, TrashError> {
    Err(TrashError::Unsupported)
}

pub fn clipboard_set_files(_paths: &[PathBuf], _cut: bool) -> Result<(), ClipboardError> {
    Err(ClipboardError::Unsupported)
}

pub fn clipboard_get_files() -> Result<ClipboardFiles, ClipboardError> {
    Err(ClipboardError::Unsupported)
}

pub fn clipboard_forget(_paths: &[PathBuf]) -> Result<(), ClipboardError> {
    Err(ClipboardError::Unsupported)
}

pub fn rename_no_replace(_from: &Path, _to: &Path) -> io::Result<()> {
    unsupported()
}

pub fn attach_parent_console() -> bool {
    false
}

pub fn output_is_connected() -> bool {
    true
}

/// Nothing here has a registry that says where a folder is. The user's own
/// folder is the one a session cannot do without.
pub fn fixed_folders() -> Vec<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from).into_iter().collect()
}

pub fn places() -> Vec<Place> {
    let mut out = Vec::new();
    if let Some(home) = std::env::var_os("HOME").map(PathBuf::from).filter(|p| p.is_dir()) {
        for (label, sub) in [("Desktop", "Desktop"), ("Documents", "Documents"), ("Downloads", "Downloads")] {
            let p = home.join(sub);
            if p.is_dir() {
                out.push(Place { label: label.to_string(), path: p });
            }
        }
        out.insert(0, Place { label: "Home".to_string(), path: home });
    }
    out.push(Place { label: "/".to_string(), path: PathBuf::from("/") });
    out
}
