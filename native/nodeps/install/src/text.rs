//! Every sentence a person is shown.
//!
//! In one file so that they can be read together, and so that a test can hold
//! the ones that carry a promise — where things go, what is and is not removed.

use crate::args::Mode;
use crate::install::{Aborted, Installed};
use crate::layout::Layout;
use crate::payload::{Payload, CARRIED, RETIRED, UNINSTALLER};
use crate::ports::{Notice, Prompt, Tone};
use crate::uninstall::{Left, Removed};
use crate::{Failure, HOMEPAGE, UNINSTALL_KEY};
use std::cmp::Ordering;
use std::fmt::Write as _;

/// The title of every window.
pub const TITLE: &str = "Sift Setup";

/// What the program is, said before anyone installs it.
///
/// The second sentence is a claim about the program, not about the setup, and
/// it is made of whichever program this setup carries: the one built beside
/// it, or an earlier release's (`installer_for`). So it says only what is true
/// of all of them. Until 1.3.0 it said that Sift "does not copy, move or
/// delete anything yet", which the program of 1.3.0 would have made false.
pub const ABOUT: &str = "Sift is a file manager for Windows. This is a preview: much of what a file manager \
does is still missing.";

pub const USAGE: &str = "\
usage: Sift-Setup [--quiet] [--uninstall] [--dry-run]

Installs Sift for the current user. Administrator rights are not needed.

  (no option)   ask, then install
  --quiet       do not ask and show no window; the exit code says how it went
  --uninstall   remove Sift instead
  --dry-run     say what would be done, and do nothing
  --version     print the version and exit
  --help        print this and exit

exit codes: 0 done, 1 failed, 2 the command line was not understood, 3 cancelled";

/// Compare two versions number by number: 1.10.0 is newer than 1.9.0. A part
/// that is not a number counts as zero, and a missing part as zero too.
pub fn compare(a: &str, b: &str) -> Ordering {
    let parts = |v: &str| -> Vec<u64> { v.trim().split('.').map(|part| part.trim().parse().unwrap_or(0)).collect() };
    let (a, b) = (parts(a), parts(b));
    (0..a.len().max(b.len()))
        .map(|i| a.get(i).copied().unwrap_or(0).cmp(&b.get(i).copied().unwrap_or(0)))
        .find(|order| order.is_ne())
        .unwrap_or(Ordering::Equal)
}

/// The question asked before installing. `previous` is the version already on
/// the machine, if there is one.
pub fn install_question(version: &str, previous: Option<&str>, layout: &Layout) -> Prompt {
    let (heading, accept) = match previous {
        None => (format!("Install Sift {version}?"), "Install"),
        Some(old) => match compare(old, version) {
            Ordering::Less => (format!("Update Sift {old} to {version}?"), "Update"),
            Ordering::Equal => (format!("Install Sift {version} again?"), "Install"),
            Ordering::Greater => (format!("Replace Sift {old} with the older {version}?"), "Replace"),
        },
    };
    let body = format!(
        "{ABOUT}\n\nIt will be installed for you only, in\n{}\nwith a shortcut in the Start menu. \
         Administrator rights are not needed.",
        layout.dir.display()
    );
    Prompt { heading, body, accept, tone: Tone::Plain }
}

/// The label of the button that starts Sift once it is installed.
pub const OPEN: &str = "Open Sift";

pub fn installed(version: &str, done: Installed) -> Notice {
    let body = if done.added == 0 && done.replaced == 0 {
        "Every file was already in place.\n\nIt is in the Start menu. To remove it, open Settings, then Apps, \
         then Installed apps."
    } else {
        "It is in the Start menu. To remove it, open Settings, then Apps, then Installed apps."
    };
    Notice { heading: format!("Sift {version} is installed."), body: body.to_string(), tone: Tone::Good, offer: Some(OPEN) }
}

/// A setup program that was built without the program in it.
pub fn nothing_to_install() -> Notice {
    Notice {
        heading: "This copy of Sift Setup carries no program.".to_string(),
        body: format!("It can remove Sift, but it has nothing to install. The complete setup program is at\n{HOMEPAGE}/releases"),
        tone: Tone::Bad,
        offer: None,
    }
}

/// Asked when a file could not be replaced or removed because something has
/// it open. `the_program` says whether that file is Sift itself — the first
/// file touched, so in that case, and only then, nothing has been changed.
pub fn close_it_first(failure: &Failure, the_program: bool) -> Prompt {
    let (heading, advice) = if the_program {
        ("Sift seems to be running.", "Close Sift, then try again. Nothing has been changed.")
    } else {
        ("A file is in use.", "Close whatever has it open, then try again.")
    };
    Prompt { heading: heading.to_string(), body: format!("{failure}\n\n{advice}"), accept: "Try again", tone: Tone::Warning }
}

pub fn install_failed(aborted: &Aborted) -> Notice {
    let mut body = format!("{}\n\n", aborted.failure);
    if aborted.stuck.is_empty() {
        body.push_str("What this attempt had added has been removed again.");
    } else {
        body.push_str("This attempt added these, and could not remove them again:");
        for path in &aborted.stuck {
            // Writing to a String cannot fail.
            let _ = write!(body, "\n{}", path.display());
        }
    }
    Notice { heading: "Sift could not be installed.".to_string(), body, tone: Tone::Bad, offer: None }
}

/// The question asked before removing. `version` is what the list of installed
/// apps has, if Sift is on it.
pub fn remove_question(version: Option<&str>) -> Prompt {
    Prompt {
        heading: match version {
            Some(v) => format!("Remove Sift {v}?"),
            None => "Remove Sift?".to_string(),
        },
        body: "The program, its Start menu shortcut and its entry in the list of installed apps will be \
               removed. Your own files are not touched."
            .to_string(),
        accept: "Remove",
        tone: Tone::Plain,
    }
}

pub fn nothing_to_remove() -> Notice {
    Notice {
        heading: "Sift is not installed.".to_string(),
        body: "There is nothing to remove.".to_string(),
        tone: Tone::Plain,
        offer: None,
    }
}

pub fn removed(result: &Removed) -> Notice {
    let mut body = String::new();
    for left in &result.left {
        if !body.is_empty() {
            body.push_str("\n\n");
        }
        // Writing to a String cannot fail.
        let _ = match left {
            Left::Moved { to } => write!(
                body,
                "One file is left: this program, which Windows will not let delete itself. It has moved to\n{}\n\
                 and can be deleted, or left for Windows to clear with the other temporary files.",
                to.display()
            ),
            Left::File { path, cause } => write!(body, "{} could not be removed: {cause}", path.display()),
            Left::Folder { path, cause } => write!(
                body,
                "The folder {} was left in place, because something that is not Sift's is in it or has it open: \
                 {cause}",
                path.display()
            ),
        };
    }
    Notice { heading: "Sift has been removed.".to_string(), body, tone: Tone::Good, offer: None }
}

pub fn remove_failed(failure: &Failure) -> Notice {
    Notice {
        heading: "Sift could not be removed.".to_string(),
        body: failure.to_string(),
        tone: Tone::Bad,
        offer: None,
    }
}

/// What `--dry-run` prints: every place that would be written, or every place
/// that would be cleared, and what is there now.
pub fn plan(
    mode: Mode,
    version: &str,
    layout: &Layout,
    payload: Option<&Payload<'_>>,
    installed: Option<&str>,
    dialogs: &str,
) -> String {
    let mut out = String::new();
    // Writing to a String cannot fail.
    match mode {
        Mode::Install => {
            let _ = writeln!(out, "Sift {version} setup: what it would do. Nothing has been done.");
            let _ = writeln!(out, "  folder:     {}", layout.dir.display());
            match payload {
                Some(payload) => {
                    for item in payload.items() {
                        let _ = writeln!(out, "  file:       {} ({} bytes)", item.name, item.bytes.len());
                    }
                    let _ = writeln!(out, "  file:       {UNINSTALLER} (this program)");
                }
                None => {
                    let _ = writeln!(out, "  file:       none: this copy carries no program and can only remove Sift");
                }
            }
        }
        Mode::Uninstall => {
            let _ = writeln!(out, "Sift setup: what it would remove. Nothing has been done.");
            let _ = writeln!(out, "  folder:     {} (if that leaves it empty)", layout.dir.display());
            for name in CARRIED.iter().chain(RETIRED.iter()).chain(std::iter::once(&UNINSTALLER)) {
                let _ = writeln!(out, "  file:       {name}");
            }
        }
    }
    let _ = writeln!(out, "  shortcut:   {}", layout.shortcut.display());
    let _ = writeln!(out, "  registry:   HKCU\\{UNINSTALL_KEY}");
    let _ = writeln!(out, "  installed:  {}", installed.map_or("no".to_string(), |v| format!("Sift {v}")));
    let _ = writeln!(out, "  dialogs:    {dialogs}");
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::{Path, PathBuf};

    fn layout() -> Layout {
        Layout::for_user(Path::new("/home/a b/programs"), Path::new("/home/a b/menu"), vec![PathBuf::from("/tmp")])
    }

    #[test]
    fn versions_are_compared_as_numbers_not_as_text() {
        assert_eq!(compare("1.2.0", "1.2.0"), Ordering::Equal);
        assert_eq!(compare("1.9.0", "1.10.0"), Ordering::Less);
        assert_eq!(compare("2.0.0", "1.99.99"), Ordering::Greater);
        assert_eq!(compare("1.2", "1.2.0"), Ordering::Equal);
        assert_eq!(compare("1.2.0.1", "1.2"), Ordering::Greater);
        assert_eq!(compare(" 1.2.0 ", "1.2.0"), Ordering::Equal);
        // Not a number: counted as zero rather than refused. The worst this
        // does is word the question as an update when it is not one.
        assert_eq!(compare("1.x.0", "1.0.0"), Ordering::Equal);
        assert_eq!(compare("", "0.0.1"), Ordering::Less);
    }

    #[test]
    fn the_question_says_what_is_about_to_happen_to_which_version() {
        let l = layout();
        let fresh = install_question("1.2.0", None, &l);
        assert_eq!((fresh.heading.as_str(), fresh.accept), ("Install Sift 1.2.0?", "Install"));
        let update = install_question("1.2.0", Some("1.1.0"), &l);
        assert_eq!((update.heading.as_str(), update.accept), ("Update Sift 1.1.0 to 1.2.0?", "Update"));
        let again = install_question("1.2.0", Some("1.2.0"), &l);
        assert_eq!((again.heading.as_str(), again.accept), ("Install Sift 1.2.0 again?", "Install"));
        let older = install_question("1.2.0", Some("1.10.0"), &l);
        assert_eq!((older.heading.as_str(), older.accept), ("Replace Sift 1.10.0 with the older 1.2.0?", "Replace"));
    }

    #[test]
    fn the_question_says_where_and_that_no_administrator_is_needed() {
        let l = layout();
        let q = install_question("1.2.0", None, &l);
        assert!(q.body.contains(&l.dir.display().to_string()), "{}", q.body);
        assert!(q.body.contains("for you only"), "{}", q.body);
        assert!(q.body.contains("Administrator rights are not needed"), "{}", q.body);
        assert!(q.body.starts_with(ABOUT));
    }

    #[test]
    fn what_is_said_of_the_program_is_true_of_any_the_setup_may_carry() {
        // This setup may carry the program built beside it or an earlier
        // release's, so it names no ability that one has and another lacks.
        assert!(ABOUT.contains("This is a preview"), "{ABOUT}");
        for claim in ["does not copy", "does not move", "does not delete", "does not rename"] {
            assert!(!ABOUT.contains(claim), "{ABOUT:?} says {claim:?}, which stopped being true in 1.3.0");
        }
    }

    #[test]
    fn removing_promises_not_to_touch_the_users_files() {
        let q = remove_question(Some("1.2.0"));
        assert_eq!(q.heading, "Remove Sift 1.2.0?");
        assert_eq!(q.accept, "Remove");
        assert!(q.body.contains("Your own files are not touched"));
        assert_eq!(remove_question(None).heading, "Remove Sift?");
    }

    #[test]
    fn whatever_was_left_behind_is_named() {
        let clean = removed(&Removed { anything: true, left: Vec::new() });
        assert_eq!((clean.heading.as_str(), clean.body.as_str()), ("Sift has been removed.", ""));

        let result = Removed {
            anything: true,
            left: vec![
                Left::Moved { to: PathBuf::from("/tmp/sift-uninstall-7.tmp") },
                Left::Folder { path: PathBuf::from("/p/Sift"), cause: std::io::Error::other("not empty") },
                Left::File { path: PathBuf::from("/p/Sift/LICENSE.txt"), cause: std::io::Error::other("held") },
            ],
        };
        let n = removed(&result);
        assert!(n.body.contains("/tmp/sift-uninstall-7.tmp"), "{}", n.body);
        assert!(n.body.contains("/p/Sift was left in place") && n.body.contains("not empty"), "{}", n.body);
        assert!(n.body.contains("LICENSE.txt could not be removed: held"), "{}", n.body);
        assert_eq!(n.body.matches("\n\n").count(), 2, "one blank line between each: {}", n.body);
    }

    #[test]
    fn the_plan_lists_every_place_that_would_be_written() {
        let l = layout();
        let payload = Payload::new(&[("sift.exe", b"MZ.."), ("LICENSE.txt", b"MIT")]).unwrap();
        let text = plan(Mode::Install, "1.2.0", &l, Some(&payload), Some("1.1.0"), "task dialog");
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines[0], "Sift 1.2.0 setup: what it would do. Nothing has been done.");
        assert!(lines.contains(&format!("  folder:     {}", l.dir.display()).as_str()), "{text}");
        assert!(lines.contains(&"  file:       sift.exe (4 bytes)"), "{text}");
        assert!(lines.contains(&"  file:       LICENSE.txt (3 bytes)"), "{text}");
        assert!(lines.contains(&"  file:       uninstall.exe (this program)"), "{text}");
        assert!(lines.contains(&format!("  shortcut:   {}", l.shortcut.display()).as_str()), "{text}");
        assert!(lines.contains(&format!("  registry:   HKCU\\{UNINSTALL_KEY}").as_str()), "{text}");
        assert!(lines.contains(&"  installed:  Sift 1.1.0"), "{text}");
        assert!(lines.contains(&"  dialogs:    task dialog"), "{text}");

        let empty = plan(Mode::Install, "1.2.0", &l, None, None, "none");
        assert!(empty.contains("carries no program"), "{empty}");
        assert!(empty.contains("  installed:  no\n"), "{empty}");
    }

    #[test]
    fn the_plan_for_removing_lists_every_name_removal_knows() {
        let l = layout();
        let text = plan(Mode::Uninstall, "1.2.0", &l, None, Some("1.2.0"), "task dialog");
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines[0], "Sift setup: what it would remove. Nothing has been done.");
        assert!(lines.contains(&format!("  folder:     {} (if that leaves it empty)", l.dir.display()).as_str()), "{text}");
        // By name, and with no sizes: it removes whatever has these names,
        // whichever version put them there.
        for name in ["sift.exe", "LICENSE.txt", "THIRD-PARTY-NOTICES.txt", "uninstall.exe"] {
            assert!(lines.contains(&format!("  file:       {name}").as_str()), "{name}: {text}");
        }
        assert_eq!(lines.iter().filter(|line| line.starts_with("  file:")).count(), 4, "{text}");
        assert!(lines.contains(&format!("  shortcut:   {}", l.shortcut.display()).as_str()), "{text}");
        assert!(lines.contains(&"  installed:  Sift 1.2.0"), "{text}");
    }

    #[test]
    fn the_usage_names_every_option_the_parser_takes() {
        for option in ["--quiet", "--uninstall", "--dry-run", "--version", "--help"] {
            assert!(USAGE.contains(option), "{option}");
        }
        assert!(USAGE.contains("0 done, 1 failed, 2 the command line was not understood, 3 cancelled"));
    }
}
