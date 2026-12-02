//! Sift's setup program: installs Sift for the current user, and removes it.
//!
//! This file is the wiring. What installing means is decided in `sift-install`,
//! which is given the machine through three ports; `machine.rs` makes those
//! ports out of `sift-platform`'s functions. Nothing here decides what is
//! written or removed.
//!
//! In a release build this is a windowed program, so that starting it from the
//! downloads folder does not open a console window behind the question.
//! `--quiet` and `--dry-run` write to the terminal or the pipe they were started
//! from, as `sift --dump` does.
//!
//! The same file is kept beside the installed program as `uninstall.exe`. Run
//! under that name it removes Sift, which is what the name says.

#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
#![forbid(unsafe_code)]

mod machine;

use sift_install::args::{self, Invocation, Mode, Options};
use sift_install::payload::Payload;
use sift_install::ports::{Disk, Quiet};
use sift_install::run::{self, Exit, Outcome, Setup};
use sift_install::{text, Layout};
use sift_platform::desktop;
use std::path::Path;
use std::process::ExitCode;

// PAYLOAD: the files to install, embedded by build.rs.
include!(concat!(env!("OUT_DIR"), "/payload.rs"));

/// The version this copy installs: the workspace's, unless the build was told
/// otherwise.
const VERSION: &str = env!("SIFT_SETUP_VERSION");

fn main() -> ExitCode {
    // First, before anything can cause a library to be loaded.
    desktop::restrict_library_search();
    sift_platform::attach_parent_console();

    let this_program = std::env::current_exe().ok();
    let name = this_program.as_deref().and_then(Path::file_stem);
    let options = match args::parse(std::env::args_os().skip(1), name) {
        Ok(Invocation::Run(options)) => options,
        Ok(Invocation::Help) => {
            println!("{}", text::USAGE);
            return ExitCode::SUCCESS;
        }
        Ok(Invocation::Version) => {
            println!("Sift Setup {VERSION}");
            return ExitCode::SUCCESS;
        }
        Err(message) => {
            eprintln!("Sift Setup: {message}\n\n{}", text::USAGE);
            return code(Exit::Usage);
        }
    };

    let Some(layout) = machine::layout() else {
        eprintln!("Sift Setup: this program installs Sift on Windows, and Windows did not say where this user's programs go.");
        return code(Exit::Failed);
    };

    // A program holds its working folder open, and a folder that is held open
    // cannot be removed. Started from its own folder as `uninstall.exe`, that
    // folder is the one to remove — so stand somewhere else.
    let _ = std::env::set_current_dir(std::env::temp_dir());

    let outcome = act(options, &layout, this_program.as_deref());
    if outcome.open {
        // Asked for from the last dialog. Failing to start it does not undo
        // the install, so it is said and nothing more.
        if let Err(e) = std::process::Command::new(layout.program()).current_dir(&layout.dir).spawn() {
            eprintln!("Sift Setup: Sift is installed, but could not be started: {e}");
        }
    }
    code(outcome.exit)
}

fn code(exit: Exit) -> ExitCode {
    ExitCode::from(exit as u8)
}

/// What this copy carries, if it carries a program at all.
fn payload() -> Option<Payload<'static>> {
    // build.rs checked the names against the same list, so the only way this
    // fails is the one it is meant to catch: nothing was embedded.
    Payload::new(PAYLOAD).ok()
}

fn act(options: Options, layout: &Layout, this_program: Option<&Path>) -> Outcome {
    let payload = payload();
    let mut host = machine::Windows;
    let tag = std::process::id().to_string();

    if options.dry_run {
        let setup = Setup { layout, payload: payload.as_ref(), version: VERSION, image: &[], tag: &tag };
        print!("{}", run::plan(options.mode, &setup, &host, machine::dialogs()));
        return Outcome { exit: Exit::Done, open: false };
    }

    // The uninstaller is this program, written out again. Only an install
    // needs the bytes.
    let image = match options.mode {
        Mode::Uninstall => Vec::new(),
        Mode::Install => match this_program.map(std::fs::read) {
            Some(Ok(bytes)) if !bytes.is_empty() => bytes,
            Some(Ok(_)) | None => {
                eprintln!("Sift Setup: this program could not find its own file, which it keeps as the uninstaller.");
                return Outcome { exit: Exit::Failed, open: false };
            }
            Some(Err(e)) => {
                eprintln!("Sift Setup: this program could not read its own file, which it keeps as the uninstaller: {e}");
                return Outcome { exit: Exit::Failed, open: false };
            }
        },
    };
    let setup = Setup { layout, payload: payload.as_ref(), version: VERSION, image: &image, tag: &tag };

    if options.quiet {
        let (mut out, mut err) = (std::io::stdout(), std::io::stderr());
        run::run(options.mode, &setup, &Disk, &mut host, &mut Quiet { out: &mut out, err: &mut err })
    } else {
        run::run(options.mode, &setup, &Disk, &mut host, &mut machine::Dialogs)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plain_build_carries_nothing_and_knows_it() {
        // `cargo test` does not set SIFT_SETUP_PAYLOAD, so this is the copy
        // that cannot install. If a payload ever is set for a test build, it
        // has to be a complete one.
        match payload() {
            None => assert!(PAYLOAD.is_empty(), "files were embedded but are not a payload: {:?}", names()),
            Some(payload) => assert_eq!(payload.items()[0].name, sift_install::payload::PROGRAM),
        }
    }

    fn names() -> Vec<&'static str> {
        PAYLOAD.iter().map(|(name, _)| *name).collect()
    }

    #[test]
    fn the_version_is_three_numbers() {
        let parts: Vec<&str> = VERSION.split('.').collect();
        assert_eq!(parts.len(), 3, "{VERSION}");
        assert!(parts.iter().all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit())), "{VERSION}");
    }

    #[test]
    fn the_exit_codes_are_the_ones_the_usage_text_promises() {
        assert_eq!((Exit::Done as u8, Exit::Failed as u8, Exit::Usage as u8, Exit::Cancelled as u8), (0, 1, 2, 3));
        assert!(text::USAGE.contains("0 done, 1 failed, 2 the command line was not understood, 3 cancelled"));
    }
}
