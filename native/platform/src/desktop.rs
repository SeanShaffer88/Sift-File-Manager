//! What a setup program needs from the desktop: the registry, a few of the
//! user's folders, Start menu shortcuts, and a dialog to ask a question in.
//!
//! These are the operations, with ordinary Rust types on both sides. What they
//! were used *for* — which key, which values, which folder — was decided in
//! `sift-install`, which had no way to call Windows; this module has no opinion
//! about installing anything.
//!
//! Since 1.8.0 there is no setup program here: it is CrimsonInstall, with Sift
//! packed into it. `sift.exe` uses the dialog. The registry, the folders and
//! the shortcut are called by their own tests and by nothing else, and are to
//! be deleted (ROADMAP.md, "Decided, and not done").
//!
//! On systems that are not Windows every function says it is unsupported.

use crate::sys;
use std::io;
use std::path::{Path, PathBuf};

/// One value under a registry key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RegistryValue<'a> {
    Text(&'a str),
    Number(u32),
}

/// The only part of the registry these functions will touch: the current
/// user's `Software` key, and below it.
const ROOT: &str = "Software";

/// Check a key name before it reaches Windows.
///
/// A key is written relative to the current user's root, with `\` between the
/// parts, and must be under `Software` and not `Software` itself. Nothing here
/// needs to write anywhere else, so nothing here can.
fn checked(key: &str) -> io::Result<&str> {
    let mut parts = key.split('\\');
    let rooted = parts.next().is_some_and(|first| first.eq_ignore_ascii_case(ROOT));
    let rest: Vec<&str> = parts.collect();
    let well_formed = !rest.is_empty() && rest.iter().all(|part| !part.is_empty() && !part.contains(['/', '\0']));
    if rooted && well_formed {
        Ok(key)
    } else {
        Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{key:?} is not a key under the current user's Software key"),
        ))
    }
}

/// Set one value under a key of the current user's registry, creating the key
/// if it is not there.
pub fn registry_write(key: &str, name: &str, value: RegistryValue<'_>) -> io::Result<()> {
    sys::registry_write(checked(key)?, name, value)
}

/// A text value from the current user's registry. `None` if the key or the
/// value is not there; an error if it is there and is not text.
pub fn registry_read_text(key: &str, name: &str) -> io::Result<Option<String>> {
    sys::registry_read_text(checked(key)?, name)
}

/// Delete a key of the current user's registry, and return whether it was
/// there. The key must have no subkeys: this never removes a tree.
pub fn registry_delete_key(key: &str) -> io::Result<bool> {
    sys::registry_delete_key(checked(key)?)
}

/// A folder that belongs to the current user.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UserFolder {
    /// Where programs installed for one user go: `%LOCALAPPDATA%\Programs`.
    Programs,
    /// The Start menu's list of programs.
    StartMenuPrograms,
    /// `%LOCALAPPDATA%`.
    LocalAppData,
}

/// Where Windows says a user folder is. The folder is not created and need not
/// exist. `None` if Windows does not say, and always on other systems.
pub fn user_folder(which: UserFolder) -> Option<PathBuf> {
    sys::user_folder(which)
}

/// A shortcut to create.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShortcutSpec<'a> {
    /// The shortcut file itself, ending in `.lnk`.
    pub link: &'a Path,
    /// What it starts.
    pub target: &'a Path,
    /// The folder the program starts in.
    pub start_in: &'a Path,
    /// The line shown when the pointer rests on it.
    pub description: &'a str,
}

/// Create a shortcut, replacing one of the same name. The shell writes the
/// file; this only tells it what to put in it.
pub fn create_shortcut(spec: &ShortcutSpec<'_>) -> io::Result<()> {
    sys::create_shortcut(spec)
}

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_keys_under_the_users_software_key_are_accepted() {
        for good in [
            r"Software\Sift",
            r"Software\Microsoft\Windows\CurrentVersion\Uninstall\Sift",
            r"SOFTWARE\Sift",
            r"software\A B\c.d",
        ] {
            assert_eq!(checked(good).ok(), Some(good), "{good}");
        }
        for bad in [
            "",
            "Software",
            r"Software\",
            r"\Software\Sift",
            r"Software\\Sift",
            r"Software\Sift\",
            r"System\CurrentControlSet",
            r"Environment",
            r"Softwares\Sift",
            "Software/Sift",
            r"Software\Si/ft",
            "Software\\Sift\0\\x",
            r"HKEY_CURRENT_USER\Software\Sift",
        ] {
            let err = checked(bad).expect_err(bad);
            assert_eq!(err.kind(), io::ErrorKind::InvalidInput, "{bad:?}");
        }
    }

    #[test]
    fn a_refused_key_never_reaches_the_system() {
        // On every system: the check comes first, so the answer is "invalid",
        // not "unsupported" and not whatever Windows would have done.
        let kind = |r: io::Result<()>| r.unwrap_err().kind();
        assert_eq!(kind(registry_write("Environment", "Path", RegistryValue::Text("x"))), io::ErrorKind::InvalidInput);
        assert_eq!(kind(registry_read_text("Software", "x").map(|_| ())), io::ErrorKind::InvalidInput);
        assert_eq!(kind(registry_delete_key("Software").map(|_| ())), io::ErrorKind::InvalidInput);
        assert_eq!(kind(registry_delete_key("").map(|_| ())), io::ErrorKind::InvalidInput);
    }
}
