//! Taking Sift off the machine.
//!
//! Removal works from the list of names in `payload`, one file at a time, and
//! removes the folder only if that leaves it empty. It does not read the
//! registry to find out where to delete, and it has no recursive delete to
//! misuse: the most it can do to a folder that is not Sift's is remove a few
//! files with exactly Sift's names from it.

use crate::layout::{staged, Layout};
use crate::payload::{CARRIED, PROGRAM, RETIRED, UNINSTALLER};
use crate::ports::{Files, Host};
use crate::{Failure, Step, UNINSTALL_KEY};
use std::io;
use std::path::{Path, PathBuf};

/// Something removal could not take away.
#[derive(Debug)]
pub enum Left {
    /// The uninstaller could not delete itself, so it moved itself here. This
    /// is the usual case, not a fault: it is how a program empties the folder
    /// it is running from.
    Moved { to: PathBuf },
    /// A file that is still where it was.
    File { path: PathBuf, cause: io::Error },
    /// The program's folder: something that is not Sift's is in it, or
    /// something has it open.
    Folder { path: PathBuf, cause: io::Error },
}

/// What a removal did.
#[derive(Debug, Default)]
pub struct Removed {
    /// Whether there was anything of Sift's to remove at all.
    pub anything: bool,
    pub left: Vec<Left>,
}

/// Delete a file. `Ok(false)` means it was not there, which is not an error:
/// the aim is for it to be gone.
fn gone(files: &dyn Files, path: &Path) -> io::Result<bool> {
    match files.remove_file(path) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

/// Remove Sift.
///
/// `tag` makes the name the uninstaller takes if it has to move itself out of
/// the way; the process id is a good one.
///
/// An `Err` means the program itself could not be removed, or the entry in the
/// list of installed apps could not, and in the first case nothing else was
/// touched. Lesser leftovers are reported in [`Removed::left`].
pub fn uninstall(layout: &Layout, tag: &str, files: &dyn Files, host: &mut dyn Host) -> Result<Removed, Failure> {
    let mut removed = Removed::default();

    // The program first. If it is running it cannot be deleted, and then the
    // right outcome is an install that is still whole and still listed, with a
    // message — not one with its shortcut and its entry already gone.
    let program = layout.program();
    match gone(files, &program) {
        Ok(was_there) => removed.anything |= was_there,
        Err(cause) => {
            return Err(Failure { step: Step::Remove, target: program.display().to_string(), cause });
        }
    }

    // The other files, and anything an install that was cut short left staged
    // beside them.
    let others = CARRIED.iter().chain(RETIRED.iter()).filter(|name| **name != PROGRAM).map(|name| layout.file(name));
    let unfinished = CARRIED.iter().chain(std::iter::once(&UNINSTALLER)).map(|name| staged(&layout.file(name)));
    for path in others.chain(unfinished).chain(std::iter::once(layout.shortcut.clone())) {
        match gone(files, &path) {
            Ok(was_there) => removed.anything |= was_there,
            Err(cause) => removed.left.push(Left::File { path, cause }),
        }
    }

    match host.delete_key(UNINSTALL_KEY) {
        Ok(was_there) => removed.anything |= was_there,
        Err(cause) => {
            // The uninstaller is still in place, so this can be run again.
            return Err(Failure { step: Step::Unregister, target: format!("HKCU\\{UNINSTALL_KEY}"), cause });
        }
    }

    // The uninstaller last. Run from somewhere else it is an ordinary file.
    // Run from its own folder it is this program, which Windows will not
    // delete but will let be moved; once it is out, the folder can go.
    let uninstaller = layout.uninstaller();
    match gone(files, &uninstaller) {
        Ok(was_there) => removed.anything |= was_there,
        Err(cause) => {
            removed.anything = true;
            let name = format!("sift-uninstall-{tag}.tmp");
            let moved = layout.scratch.iter().map(|dir| dir.join(&name)).find(|to| files.rename(&uninstaller, to).is_ok());
            removed.left.push(match moved {
                Some(to) => Left::Moved { to },
                None => Left::File { path: uninstaller, cause },
            });
        }
    }

    match files.remove_dir(&layout.dir) {
        Ok(()) => removed.anything = true,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(cause) => removed.left.push(Left::Folder { path: layout.dir.clone(), cause }),
    }

    Ok(removed)
}

/// Whether anything of Sift's is on the machine: the entry, the program or the
/// uninstaller.
pub fn anything_installed(layout: &Layout, files: &dyn Files, host: &dyn Host) -> bool {
    crate::install::installed_version(host).is_some()
        || files.exists(&layout.program())
        || files.exists(&layout.uninstaller())
}
