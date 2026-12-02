//! What installing Sift means, with the operating system left out.
//!
//! Sift is installed for one user, without administrator rights:
//!
//! ```text
//! %LOCALAPPDATA%\Programs\Sift\        sift.exe, uninstall.exe, the licences
//! Start menu\Programs\Sift.lnk         the shortcut
//! HKCU\...\Uninstall\Sift              the entry in the list of installed apps
//! ```
//!
//! | Module      | Owns                                                             |
//! |-------------|------------------------------------------------------------------|
//! | `args`      | the setup program's command line                                 |
//! | `payload`   | the closed list of files a setup may carry, and its checks       |
//! | `layout`    | where each thing goes                                            |
//! | `ports`     | [`Files`], [`Host`] and [`Ui`]: the outside world, as traits     |
//! | `install`   | putting it there, and taking back what a failed attempt added    |
//! | `uninstall` | removing what was put there, and nothing else                    |
//! | `text`      | every sentence a person is shown                                 |
//! | `run`       | the conversation: ask, do it, say how it went                    |
//!
//! Three rules, each of which a test holds:
//!
//! 1. **Nothing is deleted that was not put there.** Removal works from a
//!    closed list of file names and removes a folder only when it is empty.
//!    There is no recursive delete anywhere in this crate.
//! 2. **The program is the first thing touched.** It is the one file that can
//!    be in use. If it cannot be replaced or removed, nothing else has changed
//!    yet and the attempt stops there.
//! 3. **A failed install takes back what it added.** Files that were not there
//!    before are removed again; files that were replaced stay replaced, because
//!    a newer program with an older licence beside it still runs.

#![forbid(unsafe_code)]

pub mod args;
pub mod install;
pub mod layout;
pub mod payload;
pub mod ports;
pub mod run;
pub mod text;
pub mod uninstall;

pub use layout::Layout;
pub use payload::Payload;
pub use ports::{Disk, Files, Host, Ui};

use std::fmt;
use std::io;

/// The name the program goes by wherever a person sees one.
pub const PRODUCT: &str = "Sift";
/// Who publishes it, as the list of installed apps shows it.
pub const PUBLISHER: &str = "Sean Shaffer";
/// Where it comes from.
pub const HOMEPAGE: &str = "https://github.com/SeanShaffer88/Sift-File-Manager";
/// The registry key, under the current user's root, that puts Sift in the list
/// of installed apps. It has no subkeys, and is removed by name, not as a tree.
pub const UNINSTALL_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\Sift";

/// What was being done when something went wrong.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// Creating the folder the program lives in.
    Folder,
    /// Writing a file into it.
    Write,
    /// Removing a file from it.
    Remove,
    /// Creating the Start menu shortcut.
    Shortcut,
    /// Adding Sift to the list of installed apps.
    Register,
    /// Taking it off that list.
    Unregister,
}

/// A step that failed: which one, on what, and what the system said.
#[derive(Debug)]
pub struct Failure {
    pub step: Step,
    /// The file, folder or registry key concerned, as text for a person.
    pub target: String,
    pub cause: io::Error,
}

impl Failure {
    /// Whether this looks like a file that is open somewhere — which, for the
    /// program itself, means Sift is running. Worth asking the user to close
    /// it and trying again; nothing else here is.
    pub fn in_use(&self) -> bool {
        matches!(self.step, Step::Write | Step::Remove) && busy(&self.cause)
    }
}

/// Windows refuses to replace or delete a running program with "access is
/// denied" (5), and a file that another program holds open with "sharing
/// violation" (32). Both mean the same thing to a person.
fn busy(cause: &io::Error) -> bool {
    const SHARING_VIOLATION: i32 = 32;
    cause.kind() == io::ErrorKind::PermissionDenied
        || (cfg!(windows) && cause.raw_os_error() == Some(SHARING_VIOLATION))
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Failure { step, target, cause } = self;
        match step {
            Step::Folder => write!(f, "The folder {target} could not be created: {cause}"),
            Step::Write => write!(f, "{target} could not be written: {cause}"),
            Step::Remove => write!(f, "{target} could not be removed: {cause}"),
            Step::Shortcut => write!(f, "The Start menu shortcut {target} could not be created: {cause}"),
            Step::Register => write!(f, "Sift could not be added to the list of installed apps ({target}): {cause}"),
            Step::Unregister => {
                write!(f, "Sift could not be taken off the list of installed apps ({target}): {cause}")
            }
        }
    }
}

impl std::error::Error for Failure {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.cause)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn failure(step: Step, kind: io::ErrorKind) -> Failure {
        Failure { step, target: "C:\\x\\sift.exe".to_string(), cause: io::Error::new(kind, "no") }
    }

    #[test]
    fn only_a_file_that_is_held_open_is_worth_trying_again() {
        assert!(failure(Step::Write, io::ErrorKind::PermissionDenied).in_use());
        assert!(failure(Step::Remove, io::ErrorKind::PermissionDenied).in_use());
        // A full disk does not clear by itself, and neither does a bad name.
        assert!(!failure(Step::Write, io::ErrorKind::StorageFull).in_use());
        assert!(!failure(Step::Remove, io::ErrorKind::InvalidInput).in_use());
        // The registry and the shell refusing is not a program being open.
        assert!(!failure(Step::Register, io::ErrorKind::PermissionDenied).in_use());
        assert!(!failure(Step::Shortcut, io::ErrorKind::PermissionDenied).in_use());
        assert!(!failure(Step::Folder, io::ErrorKind::PermissionDenied).in_use());
    }

    #[test]
    fn a_failure_reads_as_a_sentence_that_names_the_thing() {
        let text = failure(Step::Remove, io::ErrorKind::PermissionDenied).to_string();
        assert!(text.starts_with("C:\\x\\sift.exe could not be removed: "), "{text}");
        let text = Failure {
            step: Step::Register,
            target: UNINSTALL_KEY.to_string(),
            cause: io::Error::other("denied"),
        }
        .to_string();
        assert!(text.contains("list of installed apps") && text.contains(UNINSTALL_KEY), "{text}");
    }

    #[test]
    fn the_registry_key_is_one_fixed_key_with_a_name_of_its_own() {
        // It is deleted by name. A key that ended at "Uninstall" would be every
        // program's entry, not this one's.
        assert!(UNINSTALL_KEY.ends_with(r"\Uninstall\Sift"));
        assert!(!UNINSTALL_KEY.starts_with('\\') && !UNINSTALL_KEY.ends_with('\\'));
        assert!(!UNINSTALL_KEY.contains("\\\\"));
    }
}
