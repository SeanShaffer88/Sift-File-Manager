//! What carries out the things the application asks for.
//!
//! Four backends, each taking the effects that are its own and handing the
//! rest on: listing and sorting; making, renaming, copying and moving; what
//! only the system can do — the shell, the clipboard and the Recycle Bin;
//! and watching the folder on screen for changes made by anything else.
//!
//! This is a file of its own so that the end-to-end test is given exactly the
//! set the window is given, and not a copy of it that could drift.

use sift_core::driver::{Backend, Wake};
use sift_fs::ops::RenameFn;
use sift_fs::{Operations, StdScanner, Workers};
use sift_platform::{Platform, Watcher};
use std::sync::Arc;

/// What a move within one drive is done with: a rename that refuses to
/// replace anything.
///
/// On Windows it is the system's own, which refuses in the same step as it
/// renames. The standard library has no such call, so everywhere else the name
/// is looked for first and then renamed, with a moment between the two.
#[cfg(windows)]
pub const RENAME: RenameFn = sift_platform::rename_no_replace;
#[cfg(not(windows))]
pub const RENAME: RenameFn = sift_fs::ops::rename_checked;

/// The backends, in the order the driver offers each effect to them. `wake`
/// is called from whichever thread finishes a piece of work.
pub fn all(wake: Wake) -> Vec<Box<dyn Backend>> {
    vec![
        Box::new(Workers::new(Arc::new(StdScanner), Arc::clone(&wake))),
        Box::new(Operations::new(RENAME, Arc::clone(&wake))),
        Box::new(Platform::new(Arc::clone(&wake))),
        Box::new(Watcher::new(wake)),
    ]
}
