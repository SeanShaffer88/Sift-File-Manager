//! The conversation: ask, do it, say how it went.
//!
//! The same code runs with a person at the machine and without one. The
//! difference is entirely in the [`Ui`] it is given, so what `--quiet` does is
//! what the dialogs do, minus the dialogs.

use crate::args::Mode;
use crate::install::{self, Request};
use crate::layout::Layout;
use crate::payload::Payload;
use crate::ports::{Files, Host, Ui};
use crate::{text, uninstall};

/// How a run ended. The numbers are the process's exit codes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Exit {
    Done = 0,
    Failed = 1,
    /// The command line was not understood. Never produced here; it is in this
    /// list so that the four codes are defined in one place.
    Usage = 2,
    Cancelled = 3,
}

/// The result of a run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Outcome {
    pub exit: Exit,
    /// The person asked for Sift to be started.
    pub open: bool,
}

impl Outcome {
    fn ended(exit: Exit) -> Outcome {
        Outcome { exit, open: false }
    }
}

/// What a setup program is, apart from the machine it runs on.
pub struct Setup<'a> {
    pub layout: &'a Layout,
    /// What it installs. `None` for a copy built without a program, which can
    /// still remove one.
    pub payload: Option<&'a Payload<'a>>,
    pub version: &'a str,
    /// Its own bytes, which become the uninstaller.
    pub image: &'a [u8],
    /// Something unique to this run, for the name the uninstaller takes when it
    /// moves itself out of the way.
    pub tag: &'a str,
}

/// Install or remove, with whatever asking and telling `ui` does.
pub fn run(mode: Mode, setup: &Setup<'_>, files: &dyn Files, host: &mut dyn Host, ui: &mut dyn Ui) -> Outcome {
    match mode {
        Mode::Install => run_install(setup, files, host, ui),
        Mode::Uninstall => run_uninstall(setup, files, host, ui),
    }
}

fn run_install(setup: &Setup<'_>, files: &dyn Files, host: &mut dyn Host, ui: &mut dyn Ui) -> Outcome {
    let Some(payload) = setup.payload else {
        ui.notify(&text::nothing_to_install());
        return Outcome::ended(Exit::Failed);
    };
    let previous = install::installed_version(host);
    if !ui.confirm(&text::install_question(setup.version, previous.as_deref(), setup.layout)) {
        return Outcome::ended(Exit::Cancelled);
    }
    let request = Request { layout: setup.layout, payload, version: setup.version, setup: setup.image };
    let program = setup.layout.program().display().to_string();
    loop {
        match install::install(&request, files, host) {
            Ok(done) => {
                let open = ui.notify(&text::installed(setup.version, done));
                return Outcome { exit: Exit::Done, open };
            }
            Err(aborted) if aborted.failure.in_use() && aborted.stuck.is_empty() => {
                // The one failure a person can put right on the spot.
                if !ui.retry(&text::close_it_first(&aborted.failure, aborted.failure.target == program)) {
                    return Outcome::ended(Exit::Failed);
                }
            }
            Err(aborted) => {
                ui.notify(&text::install_failed(&aborted));
                return Outcome::ended(Exit::Failed);
            }
        }
    }
}

fn run_uninstall(setup: &Setup<'_>, files: &dyn Files, host: &mut dyn Host, ui: &mut dyn Ui) -> Outcome {
    if !uninstall::anything_installed(setup.layout, files, host) {
        // Asked to make sure Sift is gone, and it is.
        ui.notify(&text::nothing_to_remove());
        return Outcome::ended(Exit::Done);
    }
    let version = install::installed_version(host);
    if !ui.confirm(&text::remove_question(version.as_deref())) {
        return Outcome::ended(Exit::Cancelled);
    }
    loop {
        match uninstall::uninstall(setup.layout, setup.tag, files, host) {
            Ok(removed) => {
                ui.notify(&text::removed(&removed));
                return Outcome::ended(Exit::Done);
            }
            Err(failure) if failure.in_use() => {
                // Only the program's removal fails this way, and it is the
                // first thing tried: nothing has been changed.
                if !ui.retry(&text::close_it_first(&failure, true)) {
                    return Outcome::ended(Exit::Failed);
                }
            }
            Err(failure) => {
                ui.notify(&text::remove_failed(&failure));
                return Outcome::ended(Exit::Failed);
            }
        }
    }
}

/// What `--dry-run` prints. `dialogs` says how this build would show its
/// questions, which only the caller knows.
pub fn plan(mode: Mode, setup: &Setup<'_>, host: &dyn Host, dialogs: &str) -> String {
    let installed = install::installed_version(host);
    text::plan(mode, setup.version, setup.layout, setup.payload, installed.as_deref(), dialogs)
}
