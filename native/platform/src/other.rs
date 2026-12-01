//! The platform functions on systems that are not Windows.
//!
//! Sift is a Windows file manager. It builds elsewhere so that everything except
//! this crate's `win32` module can be compiled and tested anywhere; on those
//! systems the shell and the clipboard say plainly that they are not available
//! rather than doing something approximate.

use sift_core::ports::{ClipboardError, ShellError, ShellVerb};
use sift_core::state::Place;
use std::path::{Path, PathBuf};

pub fn shell(_verb: ShellVerb, _path: &Path) -> Result<(), ShellError> {
    Err(ShellError::Unsupported)
}

pub fn clipboard_set(_text: &str) -> Result<(), ClipboardError> {
    Err(ClipboardError::Unsupported)
}

pub fn clipboard_get() -> Result<String, ClipboardError> {
    Err(ClipboardError::Unsupported)
}

pub fn attach_parent_console() -> bool {
    false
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
