//! Carrying out file operations with the standard library.
//!
//! [`run`] takes a [`Request`] and does it, on whatever thread it is called
//! from, reporting [`Progress`] as it goes and an [`Outcome`] at the end. It is
//! written to the two rules the core states:
//!
//! * **Nothing is replaced.** Every file is created with `create_new`, every
//!   folder with `create_dir`, and both fail if the name is there; then the next
//!   name is tried. Moving goes through a rename that refuses to replace, which
//!   the caller supplies because the standard library has none ([`RenameFn`]).
//! * **Nothing is removed that has not been copied.** A move to another drive
//!   is a copy, and the originals go only afterwards, one at a time, each only
//!   if its copy is there and the same size. A file that appeared in the folder
//!   meanwhile was never copied, so it stays, and so does the folder around it.
//!
//! Links are copied as links and never followed: a link to a folder outside
//! what was asked for must not pull that folder in, and moving one must not
//! take what it points at.
//!
//! On Windows, nothing is done to a name Windows would take for another
//! ([`misread_by_windows`]): `report.` beside `report` is refused and said,
//! because every call that named it would land on its neighbour.
//!
//! What a copy keeps: contents, the modified time, and whether it is read-only.
//! On Windows also the hidden attribute and the mark that says a file was
//! downloaded. What it does not: other alternate data streams, encryption, and
//! access-control lists, which the copy takes from the folder it lands in.

use sift_core::ops::{
    candidate, check_name, misread_by_windows, NameRules, OpError, Outcome, Progress, Request, TransferKind,
    MAX_NAME_ATTEMPTS,
};
use sift_core::ports::Cancel;
use std::ffi::{OsStr, OsString};
use std::fs::{self, File, FileTimes, FileType, Metadata, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Rename `from` to `to` without replacing anything: fail with
/// [`io::ErrorKind::AlreadyExists`] if `to` is there, and with
/// [`io::ErrorKind::CrossesDevices`] if the two are on different drives.
///
/// The standard library's rename replaces a file that is in the way, on every
/// system. Windows has a rename that does not, and the platform crate passes
/// it in; [`rename_checked`] is the next best thing, for everywhere else.
pub type RenameFn = fn(&Path, &Path) -> io::Result<()>;

/// How often progress is reported, at most.
pub const PROGRESS_EVERY: Duration = Duration::from_millis(100);

/// The size of the pieces a file is copied in. Between two of them the
/// operation can be stopped and its progress reported.
const CHUNK: usize = 256 * 1024;

/// Whether `to` names the entry `from` already is, spelled in another case.
///
/// On a folder that ignores case, `readme` and `README` are one entry, and
/// renaming one to the other must be allowed although "the name is taken". On
/// a folder that does not, they are two files and it must not. Looking at what
/// the folder lists tells the two apart: the second spelling is listed only if
/// it is a second entry.
fn same_entry_other_case(from: &Path, to: &Path) -> bool {
    let (Some(parent), Some(old), Some(new)) = (to.parent(), from.file_name(), to.file_name()) else {
        return false;
    };
    if from.parent() != Some(parent) || old == new {
        return false;
    }
    if old.to_string_lossy().to_lowercase() != new.to_string_lossy().to_lowercase() {
        return false;
    }
    match fs::read_dir(parent) {
        Ok(entries) => !entries.flatten().any(|e| e.file_name() == new),
        Err(_) => false,
    }
}

/// [`RenameFn`] with the standard library alone: look, then rename.
///
/// Between the look and the rename another program could create `to`, and a
/// file created in that instant would be replaced. That window is why Windows
/// builds use the system's own non-replacing rename instead.
pub fn rename_checked(from: &Path, to: &Path) -> io::Result<()> {
    if fs::symlink_metadata(to).is_ok() && !same_entry_other_case(from, to) {
        return Err(io::Error::new(io::ErrorKind::AlreadyExists, "something already has that name"));
    }
    fs::rename(from, to)
}

/// What became of one thing that was to be put at one name.
#[derive(Debug, PartialEq, Eq)]
enum Placed {
    /// A file or a link, complete; or anything that was moved by renaming.
    Whole,
    /// A folder was made, empty. Its contents are still to come.
    Folder,
    /// The name is in use. Nothing was written; try the next.
    Taken,
    /// It could not be done, and why has been recorded.
    Failed,
    /// The operation was stopped.
    Stopped,
}

/// Why copying a file's bytes ended early.
enum Halt {
    Stopped,
    Read(io::Error),
    Write(io::Error),
}

struct Run<'a> {
    cancel: &'a Cancel,
    rules: NameRules,
    rename: RenameFn,
    report: &'a mut dyn FnMut(Progress),
    every: Duration,
    reported: Option<Instant>,
    now: Progress,
    out: Outcome,
    buf: Vec<u8>,
    /// Folders made on the way and the permissions their originals have, put
    /// on after everything inside has been written.
    #[cfg(unix)]
    folder_modes: Vec<(PathBuf, fs::Permissions)>,
}

/// Do `request`. See the module documentation for what is promised.
pub fn run(request: &Request, rename: RenameFn, cancel: &Cancel, report: &mut dyn FnMut(Progress)) -> Outcome {
    run_every(request, rename, cancel, report, PROGRESS_EVERY)
}

/// [`run`], reporting progress no more often than `every`. Tests pass zero to
/// hear about every step.
pub fn run_every(
    request: &Request,
    rename: RenameFn,
    cancel: &Cancel,
    report: &mut dyn FnMut(Progress),
    every: Duration,
) -> Outcome {
    run_under(request, rename, cancel, report, every, NameRules::host())
}

/// [`run_every`], holding names to `rules` in place of this system's own. This
/// is how what Windows builds refuse can be tested on any system.
pub fn run_under(
    request: &Request,
    rename: RenameFn,
    cancel: &Cancel,
    report: &mut dyn FnMut(Progress),
    every: Duration,
    rules: NameRules,
) -> Outcome {
    let mut run = Run {
        cancel,
        rules,
        rename,
        report,
        every,
        reported: None,
        now: Progress::default(),
        out: Outcome::default(),
        buf: Vec::new(),
        #[cfg(unix)]
        folder_modes: Vec::new(),
    };
    match request {
        Request::NewFolder { dir, name } => run.new_folder(dir, name),
        Request::Rename { path, to } => run.rename_one(path, to),
        Request::Transfer { kind, sources, dest } => run.transfer(*kind, sources, dest),
    }
    run.out
}

/// The name to try for `name` on the `attempt`th go. The first is the name
/// exactly as the system gave it, which need not be text; only a name that has
/// to be changed anyway is put through text to change it.
fn name_to_try(name: &OsStr, is_dir: bool, beside_itself: bool, attempt: usize) -> OsString {
    if attempt == 0 && !beside_itself {
        name.to_os_string()
    } else {
        candidate(&name.to_string_lossy(), is_dir, beside_itself, attempt).into()
    }
}

/// `path` with links and odd spellings resolved, or as it is if that fails.
fn real(path: &Path) -> PathBuf {
    fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// How many things are in `sources`, at any depth, and how many bytes of file.
/// Links count as one thing and are not followed.
fn measure(sources: &[PathBuf], cancel: &Cancel) -> (u64, u64) {
    let (mut items, mut bytes) = (0u64, 0u64);
    let mut stack: Vec<PathBuf> = sources.to_vec();
    while let Some(path) = stack.pop() {
        if cancel.is_cancelled() {
            break;
        }
        let Ok(meta) = fs::symlink_metadata(&path) else {
            // It will fail again, with a message, when its turn comes.
            items += 1;
            continue;
        };
        items += 1;
        if meta.is_dir() {
            if let Ok(entries) = fs::read_dir(&path) {
                stack.extend(entries.flatten().map(|e| e.path()));
            }
        } else if meta.is_file() {
            bytes += meta.len();
        }
    }
    (items, bytes)
}

/// Whether a rename failed because the two names are on different drives.
fn crosses_drives(e: &io::Error, from: &Path, to: &Path) -> bool {
    use std::path::Component;
    if e.kind() == io::ErrorKind::CrossesDevices {
        return true;
    }
    // Windows has been known to answer "access denied" for a folder. Where the
    // paths themselves say they are on different drives, believe the paths.
    match (from.components().next(), to.components().next()) {
        (Some(Component::Prefix(a)), Some(Component::Prefix(b))) => {
            e.kind() == io::ErrorKind::PermissionDenied && a.kind() != b.kind()
        }
        _ => false,
    }
}

#[cfg(unix)]
fn make_link(points_at: &Path, _original: &Path, link: &Path) -> io::Result<()> {
    std::os::unix::fs::symlink(points_at, link)
}

#[cfg(windows)]
fn make_link(points_at: &Path, original: &Path, link: &Path) -> io::Result<()> {
    // Windows has two kinds of link and has to be told which. What the
    // original leads to decides; one that leads nowhere is made a file link.
    if fs::metadata(original).is_ok_and(|m| m.is_dir()) {
        std::os::windows::fs::symlink_dir(points_at, link)
    } else {
        std::os::windows::fs::symlink_file(points_at, link)
    }
}

#[cfg(not(any(unix, windows)))]
fn make_link(_points_at: &Path, _original: &Path, _link: &Path) -> io::Result<()> {
    Err(io::Error::new(io::ErrorKind::Unsupported, "links cannot be made on this system"))
}

/// Remove something that is not a folder: a file, or a link of either kind.
fn remove_leaf(path: &Path, kind: FileType) -> io::Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::fs::FileTypeExt;
        if kind.is_symlink_dir() {
            // A link to a folder is removed as a folder would be; what it
            // points at is not touched.
            return fs::remove_dir(path);
        }
    }
    let _ = kind;
    fs::remove_file(path)
}

/// What a new file is created with, beyond its name.
fn creation_options(original: &Metadata) -> OpenOptions {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        // Private from the first byte if the original is private. The bits
        // that let a program run as its owner are not passed on.
        options.mode(original.permissions().mode() & 0o777);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
        const HIDDEN_AND_SYSTEM: u32 = 0x2 | 0x4;
        options.attributes(original.file_attributes() & HIDDEN_AND_SYSTEM);
    }
    let _ = original;
    options
}

/// The permissions a copy of something ends up with.
fn settled_permissions(original: &Metadata) -> fs::Permissions {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::Permissions::from_mode(original.permissions().mode() & 0o777)
    }
    #[cfg(not(unix))]
    {
        original.permissions()
    }
}

/// Carry over the mark Windows keeps beside a downloaded file, which is what
/// makes it ask before running one. It is a second stream of the file, and a
/// copy made by reading and writing the first would otherwise lose it.
#[cfg(windows)]
fn carry_download_mark(from: &Path, to: &Path) {
    let stream = |path: &Path| {
        let mut name = path.as_os_str().to_os_string();
        name.push(":Zone.Identifier");
        PathBuf::from(name)
    };
    if let Ok(mark) = fs::read(stream(from)) {
        // On a drive with no streams this fails, and there is no mark to keep.
        let _ = fs::write(stream(to), mark);
    }
}

#[cfg(not(windows))]
fn carry_download_mark(_from: &Path, _to: &Path) {}

impl Run<'_> {
    fn emit(&mut self) {
        (self.report)(self.now);
        self.reported = Some(Instant::now());
    }

    /// Report progress if it is time to.
    fn tick(&mut self) {
        if self.reported.is_none_or(|at| at.elapsed() >= self.every) {
            self.emit();
        }
    }

    fn fail(&mut self, path: &Path, e: &io::Error) {
        self.out.fail(OpError::from_io(path, e));
    }

    /// Whether a path ending in `name` would reach something other than what
    /// has that name. Only under Windows' rules; elsewhere a name is a name.
    fn misread(&self, name: &OsStr) -> bool {
        self.rules == NameRules::Windows && misread_by_windows(&name.to_string_lossy())
    }

    fn one_done(&mut self) {
        self.now.items_done += 1;
        self.tick();
    }

    // ---- the three requests ----------------------------------------------------

    fn new_folder(&mut self, dir: &Path, name: &str) {
        if let Err(why) = check_name(name, self.rules) {
            self.out.fail(OpError::BadName { name: name.to_string(), why });
            return;
        }
        for attempt in 0..MAX_NAME_ATTEMPTS {
            let made = dir.join(candidate(name, true, false, attempt));
            match fs::create_dir(&made) {
                Ok(()) => {
                    self.out.created.push(made);
                    return;
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                Err(e) => {
                    self.fail(&made, &e);
                    return;
                }
            }
        }
        self.out.fail(OpError::NoFreeName { path: dir.join(name) });
    }

    fn rename_one(&mut self, path: &Path, to: &str) {
        if let Err(why) = check_name(to, self.rules) {
            self.out.fail(OpError::BadName { name: to.to_string(), why });
            return;
        }
        let (Some(parent), Some(old)) = (path.parent(), path.file_name()) else {
            let e = io::Error::new(io::ErrorKind::InvalidInput, "it has no name to change");
            self.fail(path, &e);
            return;
        };
        if self.misread(old) {
            // The rename would be done to whatever Windows took it for.
            self.out.fail(OpError::Unaddressable { path: path.to_path_buf() });
            return;
        }
        if old == OsStr::new(to) {
            self.out.untouched += 1;
            return;
        }
        let target = parent.join(to);
        match (self.rename)(path, &target) {
            Ok(()) => self.out.created.push(target),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => self.out.fail(OpError::Exists { path: target }),
            Err(e) => self.fail(path, &e),
        }
    }

    fn transfer(&mut self, kind: TransferKind, sources: &[PathBuf], dest: &Path) {
        match fs::metadata(dest) {
            Ok(meta) if meta.is_dir() => {}
            Ok(_) => {
                let e = io::Error::new(io::ErrorKind::NotADirectory, "the destination is not a folder");
                self.fail(dest, &e);
                return;
            }
            Err(e) => {
                self.fail(dest, &e);
                return;
            }
        }
        let dest_real = real(dest);
        self.buf = vec![0u8; CHUNK];
        match kind {
            TransferKind::Copy => {
                let (items, bytes) = measure(sources, self.cancel);
                self.now.items_total = items;
                self.now.bytes_total = bytes;
            }
            // A move within a drive is one rename per item, however much is
            // inside. What it costs is not known until one turns out to cross.
            TransferKind::Move => self.now.items_total = sources.len() as u64,
        }
        self.emit();
        for source in sources {
            if self.cancel.is_cancelled() {
                self.out.cancelled = true;
                break;
            }
            self.transfer_one(kind, source, dest, &dest_real);
        }
        self.emit();
    }

    /// One of the named items: find it a name in `dest` and put it there.
    fn transfer_one(&mut self, kind: TransferKind, source: &Path, dest: &Path, dest_real: &Path) {
        let Some(name) = source.file_name() else {
            let e = io::Error::new(io::ErrorKind::InvalidInput, "a drive cannot be copied or moved as a folder");
            self.fail(source, &e);
            self.one_done();
            return;
        };
        if self.misread(name) {
            // Before anything looks at it: even asking what it is would be
            // answered about its neighbour.
            self.out.fail(OpError::Unaddressable { path: source.to_path_buf() });
            self.one_done();
            return;
        }
        let meta = match fs::symlink_metadata(source) {
            Ok(meta) => meta,
            Err(e) => {
                self.fail(source, &e);
                self.one_done();
                return;
            }
        };
        let is_dir = meta.is_dir();
        if is_dir && dest_real.starts_with(real(source)) {
            // Copying a folder into itself would never finish, and moving it
            // there has no meaning.
            self.out.fail(OpError::IntoItself { path: source.to_path_buf() });
            self.one_done();
            return;
        }
        let beside_itself = source.parent().is_some_and(|parent| real(parent) == dest_real);
        if beside_itself && kind == TransferKind::Move {
            self.out.untouched += 1;
            self.one_done();
            return;
        }

        for attempt in 0..MAX_NAME_ATTEMPTS {
            let target = dest.join(name_to_try(name, is_dir, beside_itself, attempt));
            let placed = match kind {
                TransferKind::Copy => self.copy_whole(source, &meta, &target),
                TransferKind::Move => self.move_whole(source, &meta, &target),
            };
            match placed {
                Placed::Taken => continue,
                Placed::Whole | Placed::Folder => {
                    if attempt > 0 && !beside_itself {
                        self.out.renamed += 1;
                    }
                    self.out.created.push(target);
                }
                Placed::Failed => {}
                Placed::Stopped => self.out.cancelled = true,
            }
            return;
        }
        self.out.fail(OpError::NoFreeName { path: source.to_path_buf() });
        self.one_done();
    }

    // ---- copying ---------------------------------------------------------------

    /// Copy `source`, with everything inside it, to the name `target`.
    fn copy_whole(&mut self, source: &Path, meta: &Metadata, target: &Path) -> Placed {
        let placed = self.place(source, meta, target);
        let placed = match placed {
            Placed::Folder => match self.copy_inside(source, target) {
                Placed::Stopped => Placed::Stopped,
                _ => Placed::Folder,
            },
            other => other,
        };
        self.settle_folders();
        placed
    }

    /// Put one thing at one name, without going inside it: a file whole, a
    /// link as a link, a folder empty.
    fn place(&mut self, source: &Path, meta: &Metadata, target: &Path) -> Placed {
        let kind = meta.file_type();
        if kind.is_symlink() {
            self.copy_link(source, target)
        } else if kind.is_dir() {
            match fs::create_dir(target) {
                Ok(()) => {
                    #[cfg(unix)]
                    self.folder_modes.push((target.to_path_buf(), settled_permissions(meta)));
                    self.one_done();
                    Placed::Folder
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Placed::Taken,
                Err(e) => {
                    self.fail(target, &e);
                    self.one_done();
                    Placed::Failed
                }
            }
        } else if kind.is_file() {
            self.copy_file(source, meta, target)
        } else {
            self.out.fail(OpError::NotAFile { path: source.to_path_buf() });
            self.one_done();
            Placed::Failed
        }
    }

    /// Copy what is inside the folder `source` into the folder `target`, which
    /// has just been made. One failure does not stop the rest.
    fn copy_inside(&mut self, source: &Path, target: &Path) -> Placed {
        let mut folders = vec![(source.to_path_buf(), target.to_path_buf())];
        while let Some((from, to)) = folders.pop() {
            let entries = match fs::read_dir(&from) {
                Ok(entries) => entries,
                Err(e) => {
                    self.fail(&from, &e);
                    continue;
                }
            };
            for entry in entries {
                if self.cancel.is_cancelled() {
                    return Placed::Stopped;
                }
                let entry = match entry {
                    Ok(entry) => entry,
                    Err(e) => {
                        self.fail(&from, &e);
                        continue;
                    }
                };
                let child = entry.path();
                if self.misread(&entry.file_name()) {
                    // Not copied, and counted as a failure, which is what
                    // keeps a move from removing the folder it is in.
                    self.out.fail(OpError::Unaddressable { path: child });
                    self.one_done();
                    continue;
                }
                let meta = match fs::symlink_metadata(&child) {
                    Ok(meta) => meta,
                    Err(e) => {
                        self.fail(&child, &e);
                        self.one_done();
                        continue;
                    }
                };
                // In a folder that was empty a moment ago a name is taken only
                // if this drive ignores case and the original's does not.
                let mut settled = false;
                for attempt in 0..MAX_NAME_ATTEMPTS {
                    let name = name_to_try(&entry.file_name(), meta.is_dir(), false, attempt);
                    let at = to.join(name);
                    match self.place(&child, &meta, &at) {
                        Placed::Taken => continue,
                        Placed::Folder => folders.push((child.clone(), at)),
                        Placed::Whole | Placed::Failed => {}
                        Placed::Stopped => return Placed::Stopped,
                    }
                    settled = true;
                    break;
                }
                if !settled {
                    self.out.fail(OpError::NoFreeName { path: child });
                    self.one_done();
                }
            }
        }
        Placed::Whole
    }

    /// Give the folders that were made the permissions of their originals. Done
    /// last, so that a folder nobody may write to can still be filled.
    fn settle_folders(&mut self) {
        #[cfg(unix)]
        for (folder, permissions) in std::mem::take(&mut self.folder_modes).into_iter().rev() {
            if let Err(e) = fs::set_permissions(&folder, permissions) {
                self.fail(&folder, &e);
            }
        }
    }

    fn copy_file(&mut self, source: &Path, meta: &Metadata, target: &Path) -> Placed {
        let mut input = match File::open(source) {
            Ok(file) => file,
            Err(e) => {
                self.fail(source, &e);
                self.one_done();
                return Placed::Failed;
            }
        };
        let mut output = match creation_options(meta).open(target) {
            Ok(file) => file,
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => return Placed::Taken,
            Err(e) => {
                self.fail(target, &e);
                self.one_done();
                return Placed::Failed;
            }
        };
        if let Err(halt) = self.pour(&mut input, &mut output) {
            // Half a file under the name of a whole one is worse than none.
            // It is ours to remove: it did not exist before `create_new`.
            drop(output);
            let _ = fs::remove_file(target);
            match halt {
                Halt::Stopped => return Placed::Stopped,
                Halt::Read(e) => self.fail(source, &e),
                Halt::Write(e) => self.fail(target, &e),
            }
            self.one_done();
            return Placed::Failed;
        }
        carry_download_mark(source, target);
        if let Ok(modified) = meta.modified() {
            // The copy says when the contents were last changed, not when it
            // was made. Not being able to say so is not a failed copy.
            let _ = output.set_times(FileTimes::new().set_modified(modified));
        }
        drop(output);
        let _ = fs::set_permissions(target, settled_permissions(meta));
        self.one_done();
        Placed::Whole
    }

    /// Copy the bytes, a piece at a time.
    fn pour(&mut self, input: &mut File, output: &mut File) -> Result<(), Halt> {
        if self.buf.is_empty() {
            self.buf = vec![0u8; CHUNK];
        }
        loop {
            if self.cancel.is_cancelled() {
                return Err(Halt::Stopped);
            }
            let n = match input.read(&mut self.buf) {
                Ok(0) => return Ok(()),
                Ok(n) => n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(Halt::Read(e)),
            };
            output.write_all(&self.buf[..n]).map_err(Halt::Write)?;
            self.now.bytes_done += n as u64;
            self.tick();
        }
    }

    fn copy_link(&mut self, source: &Path, target: &Path) -> Placed {
        let made = fs::read_link(source).and_then(|points_at| make_link(&points_at, source, target));
        match made {
            Ok(()) => {
                self.one_done();
                Placed::Whole
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Placed::Taken,
            Err(e) => {
                self.fail(source, &e);
                self.one_done();
                Placed::Failed
            }
        }
    }

    // ---- moving ----------------------------------------------------------------

    /// Move `source` to the name `target`: by renaming it if the two are on one
    /// drive, and otherwise by copying it and then removing the original.
    fn move_whole(&mut self, source: &Path, meta: &Metadata, target: &Path) -> Placed {
        match (self.rename)(source, target) {
            Ok(()) => {
                self.one_done();
                return Placed::Whole;
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => return Placed::Taken,
            Err(e) if crosses_drives(&e, source, target) => {}
            Err(e) => {
                self.fail(source, &e);
                self.one_done();
                return Placed::Failed;
            }
        }

        // Now it is known what this one costs. It was counted as one item.
        let (items, bytes) = measure(&[source.to_path_buf()], self.cancel);
        self.now.items_total += items.saturating_sub(1);
        self.now.bytes_total += bytes;

        let failed_before = self.out.failed;
        let placed = self.copy_whole(source, meta, target);
        if !matches!(placed, Placed::Whole | Placed::Folder) {
            return placed;
        }
        if self.out.failed != failed_before {
            // Part of it did not arrive, so all of the original stays.
            return placed;
        }
        if let Err(e) = self.remove_original(source, meta, target) {
            self.out.fail(OpError::OriginalKept { path: source.to_path_buf(), message: e.to_string() });
        }
        placed
    }

    /// Remove `source`, now that `copy` exists: each file only if its copy is
    /// there and the same size, each folder only once it is empty. Whatever is
    /// in the original that the copy does not have stays where it is.
    fn remove_original(&mut self, source: &Path, meta: &Metadata, copy: &Path) -> io::Result<()> {
        if !meta.is_dir() {
            fs::symlink_metadata(copy)?;
            return remove_leaf(source, meta.file_type());
        }
        let mut first_error: Option<io::Error> = None;
        let mut note = |e: io::Error| {
            if first_error.is_none() {
                first_error = Some(e);
            }
        };
        // Folders in the order they are met, so that walking the list
        // backwards meets every folder after the folders inside it.
        let mut folders = vec![(source.to_path_buf(), copy.to_path_buf())];
        let mut next = 0;
        while next < folders.len() {
            let (from, to) = folders[next].clone();
            next += 1;
            let entries = match fs::read_dir(&from) {
                Ok(entries) => entries,
                Err(e) => {
                    note(e);
                    continue;
                }
            };
            for entry in entries.flatten() {
                if self.misread(&entry.file_name()) {
                    // It arrived after the copy was made. Removing it by name
                    // would remove its neighbour; it stays, and so does the
                    // folder around it.
                    continue;
                }
                let (child, twin) = (entry.path(), to.join(entry.file_name()));
                let Ok(kind) = entry.file_type() else { continue };
                if kind.is_dir() {
                    folders.push((child, twin));
                    continue;
                }
                let copied = match (fs::symlink_metadata(&child), fs::symlink_metadata(&twin)) {
                    (Ok(a), Ok(b)) => a.file_type().is_symlink() == b.file_type().is_symlink()
                        && (a.file_type().is_symlink() || a.len() == b.len()),
                    _ => false,
                };
                if copied {
                    if let Err(e) = remove_leaf(&child, kind) {
                        note(e);
                    }
                }
            }
        }
        for (folder, _) in folders.iter().rev() {
            if let Err(e) = fs::remove_dir(folder) {
                note(e);
            }
        }
        first_error.map_or(Ok(()), Err)
    }
}
