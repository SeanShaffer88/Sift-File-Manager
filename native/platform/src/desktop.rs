//! Asking the person a question with the dialog Windows itself uses.
//!
//! The question, the buttons and the icon are described as plain values here,
//! so they can be built and checked without a window; the translation into
//! the task-dialog calls lives in the platform code beside this file. This
//! used to also carry the helpers the old setup program needed — writing
//! registry values, making a shortcut, finding the user's folders — and those
//! were deleted once nothing but their own tests called them; the dialogs
//! stay because the shell itself asks through them.

use crate::sys;
use std::io;

/// The picture beside a dialog's heading.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    /// The program's own icon.
    App,
    Information,
    Warning,
    Error,
}

/// The standard button that closes a dialog without choosing anything.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dismiss {
    Cancel,
    Close,
}

/// How a dialog was answered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reply {
    /// One of the dialog's own buttons, by its position in [`Dialog::buttons`].
    Button(usize),
    /// Cancel or Close, the Escape key, or the window's close button.
    Dismissed,
}

/// How a dialog was shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shown {
    /// As a task dialog, with its buttons labelled as asked.
    TaskDialog,
    /// As a plain message box, because this process does not have the version
    /// of the common controls that has task dialogs.
    MessageBox,
    /// Not at all: it was told to answer itself and there was no task dialog
    /// to do that with.
    Nothing,
}

/// A question or a message, in a window of its own.
#[derive(Debug, Clone, Copy)]
pub struct Dialog<'a> {
    pub title: &'a str,
    pub heading: &'a str,
    pub body: &'a str,
    pub icon: Icon,
    /// Buttons with labels of their own, the first being the default.
    pub buttons: &'a [&'a str],
    /// The standard button shown after them.
    pub dismiss: Dismiss,
    /// Give this answer without waiting for anyone. The dialog is still
    /// created and shown, and then presses its own button: this is how the
    /// real thing is exercised on a machine with nobody at it. A program with
    /// a person in front of it leaves this as `None`.
    pub answer_itself: Option<Reply>,
}

/// Show a dialog and wait for the answer.
pub fn dialog(dialog: &Dialog<'_>) -> io::Result<(Reply, Shown)> {
    sys::dialog(dialog)
}

/// Whether [`dialog`] would show a task dialog in this process.
pub fn task_dialogs_available() -> bool {
    sys::task_dialogs_available()
}

/// From now on, look for a library asked for by bare name in the Windows system
/// folder and nowhere else. Returns whether that was arranged.
///
/// A setup program runs from the downloads folder, which is the one folder on a
/// machine most likely to hold a file somebody else chose. By default Windows
/// looks for libraries beside the program first, so a library planted there
/// under the right name would be loaded and run. Call this before anything
/// else. (The libraries the program names directly are covered separately, by a
/// flag set when it is linked; see the setup program's build script.)
pub fn restrict_library_search() -> bool {
    sys::restrict_library_search()
}
