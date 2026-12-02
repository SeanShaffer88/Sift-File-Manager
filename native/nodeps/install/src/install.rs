//! Putting Sift on the machine.

use crate::layout::{staged, Layout};
use crate::payload::{Payload, RETIRED};
use crate::ports::{Files, Host, Shortcut, Value};
use crate::{Failure, Step, HOMEPAGE, PRODUCT, PUBLISHER, UNINSTALL_KEY};
use std::io;
use std::path::{Path, PathBuf};

/// The line the shortcut shows when the pointer rests on it.
pub const DESCRIPTION: &str = "Sift, a file manager";

/// Everything one install needs to know.
pub struct Request<'a> {
    pub layout: &'a Layout,
    pub payload: &'a Payload<'a>,
    /// The version being installed, as the list of installed apps shows it.
    pub version: &'a str,
    /// The setup program's own bytes. They are written out as the uninstaller,
    /// so the thing that removes Sift is exactly the thing that installed it.
    pub setup: &'a [u8],
}

/// What an install did.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Installed {
    /// Files that were not there before.
    pub added: usize,
    /// Files that were there with different contents.
    pub replaced: usize,
    /// Files that were already exactly right, and were not written.
    pub unchanged: usize,
}

/// What happened to one file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Put {
    Added,
    Replaced,
    Unchanged,
}

/// Write `bytes` at `path`, unless they are there already.
///
/// A file that is already right is left alone. That is what makes installing
/// the same version again harmless even while Sift is running, and what lets
/// the installed uninstaller be run as a setup program: it finds itself already
/// in place and does not try to overwrite the program it is.
///
/// Otherwise the file is written beside its destination, read back, and only
/// then given its name. Until that last step the destination is whatever it
/// was.
fn put(files: &dyn Files, path: &Path, bytes: &[u8]) -> io::Result<Put> {
    let existed = match files.read(path) {
        Ok(current) if current == bytes => return Ok(Put::Unchanged),
        Ok(_) => true,
        Err(e) if e.kind() == io::ErrorKind::NotFound => false,
        // Something is there and cannot be read. Replacing it will either work
        // or say why.
        Err(_) => true,
    };
    let beside = staged(path);
    let written = files
        .write(&beside, bytes)
        .and_then(|()| files.read(&beside))
        .and_then(|back| {
            if back == bytes {
                Ok(())
            } else {
                Err(io::Error::new(io::ErrorKind::InvalidData, "the file did not read back as it was written"))
            }
        })
        .and_then(|()| files.rename(&beside, path));
    if let Err(e) = written {
        // Whatever stage it reached, the half-made copy is not left lying about.
        let _ = files.remove_file(&beside);
        return Err(e);
    }
    Ok(if existed { Put::Replaced } else { Put::Added })
}

/// What this attempt has added, so that a failure can take it back.
struct Journal {
    /// Files that were not there before, in the order they were written.
    added: Vec<PathBuf>,
    /// Folders this attempt created, innermost first: the program's folder,
    /// and above it the user's programs folder if that was missing too.
    folders: Vec<PathBuf>,
}

impl Journal {
    /// Remove what was added, and return what could not be.
    ///
    /// Files that were replaced are not in the journal and stay replaced: the
    /// old ones are gone, and a newer program beside an older licence still
    /// runs, where a restored half would not be either version.
    fn undo(&self, files: &dyn Files) -> Vec<PathBuf> {
        let mut stuck = Vec::new();
        for path in self.added.iter().rev() {
            match files.remove_file(path) {
                Ok(()) => {}
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(_) => stuck.push(path.clone()),
            }
        }
        // Only while they are empty: if something else is in one by now, it
        // stays, and so does every folder above it.
        for dir in &self.folders {
            if files.remove_dir(dir).is_err() {
                break;
            }
        }
        stuck
    }
}

/// An install that did not happen.
#[derive(Debug)]
pub struct Aborted {
    pub failure: Failure,
    /// What this attempt added and then could not remove again. Empty unless
    /// the machine is refusing deletes as well as whatever went wrong first.
    pub stuck: Vec<PathBuf>,
}

/// Install, or bring an existing install up to this version.
///
/// On failure, what this attempt added has been removed again, and anything
/// that could not be is named.
pub fn install(req: &Request<'_>, files: &dyn Files, host: &mut dyn Host) -> Result<Installed, Aborted> {
    let mut journal = Journal { added: Vec::new(), folders: Vec::new() };
    steps(req, files, host, &mut journal).map_err(|failure| Aborted { failure, stuck: journal.undo(files) })
}

fn steps(
    req: &Request<'_>,
    files: &dyn Files,
    host: &mut dyn Host,
    journal: &mut Journal,
) -> Result<Installed, Failure> {
    let layout = req.layout;
    let mut done = Installed::default();

    // Which folders are about to be created, so that exactly those can be
    // removed again: the program's own, and any missing above it. A new user
    // has no programs folder until something is first installed for them.
    let missing: Vec<PathBuf> =
        layout.dir.ancestors().take_while(|dir| !dir.as_os_str().is_empty() && !files.exists(dir)).map(Path::to_path_buf).collect();
    files.create_dir_all(&layout.dir).map_err(|cause| Failure {
        step: Step::Folder,
        target: layout.dir.display().to_string(),
        cause,
    })?;
    journal.folders = missing;

    // The program first (the payload keeps it first), the uninstaller last: a
    // folder holding the program and no uninstaller is an install that did not
    // finish, and one holding an uninstaller and no program is nothing at all.
    let carried = req.payload.items().iter().map(|item| (layout.file(item.name), item.bytes));
    for (path, bytes) in carried.chain(std::iter::once((layout.uninstaller(), req.setup))) {
        match put(files, &path, bytes) {
            Ok(Put::Added) => {
                done.added += 1;
                journal.added.push(path);
            }
            Ok(Put::Replaced) => done.replaced += 1,
            Ok(Put::Unchanged) => done.unchanged += 1,
            Err(cause) => return Err(Failure { step: Step::Write, target: path.display().to_string(), cause }),
        }
    }

    // Files an earlier version installed and this one does not. Not being able
    // to remove one is no reason to fail an update that otherwise worked.
    for name in RETIRED {
        let _ = files.remove_file(&layout.file(name));
    }

    let shortcut_was_there = files.exists(&layout.shortcut);
    host.create_shortcut(&Shortcut {
        link: layout.shortcut.clone(),
        target: layout.program(),
        start_in: layout.dir.clone(),
        description: DESCRIPTION.to_string(),
    })
    .map_err(|cause| Failure { step: Step::Shortcut, target: layout.shortcut.display().to_string(), cause })?;
    if !shortcut_was_there {
        journal.added.push(layout.shortcut.clone());
    }

    // Last, so that Sift is never listed as installed before it is.
    let size = req.payload.size().saturating_add(req.setup.len() as u64);
    host.set_values(UNINSTALL_KEY, &registration(layout, req.version, size))
        .map_err(|cause| Failure { step: Step::Register, target: format!("HKCU\\{UNINSTALL_KEY}"), cause })?;

    Ok(done)
}

/// What the list of installed apps is told.
///
/// The names are Windows' own: these are the values Settings reads to show the
/// entry and to run the uninstaller.
pub fn registration(layout: &Layout, version: &str, size_in_bytes: u64) -> Vec<(&'static str, Value)> {
    let text = Value::Text;
    let uninstaller = layout.uninstaller();
    let kilobytes = u32::try_from(size_in_bytes.div_ceil(1024)).unwrap_or(u32::MAX);
    vec![
        ("DisplayName", text(PRODUCT.to_string())),
        ("DisplayVersion", text(version.to_string())),
        ("Publisher", text(PUBLISHER.to_string())),
        ("DisplayIcon", text(layout.program().display().to_string())),
        ("InstallLocation", text(layout.dir.display().to_string())),
        // Quoted: the path has the user's name in it, and names have spaces.
        ("UninstallString", text(format!("\"{}\" --uninstall", uninstaller.display()))),
        ("QuietUninstallString", text(format!("\"{}\" --uninstall --quiet", uninstaller.display()))),
        ("URLInfoAbout", text(HOMEPAGE.to_string())),
        ("EstimatedSize", Value::Number(kilobytes)),
        // There is nothing to modify or repair: running the setup again is both.
        ("NoModify", Value::Number(1)),
        ("NoRepair", Value::Number(1)),
    ]
}

/// The version the list of installed apps has for Sift, if it is on it.
pub fn installed_version(host: &dyn Host) -> Option<String> {
    // A registry that cannot be read is treated as one with no entry: the
    // install itself will meet the same problem and report it properly.
    host.text(UNINSTALL_KEY, "DisplayVersion").ok().flatten().filter(|v| !v.trim().is_empty())
}
