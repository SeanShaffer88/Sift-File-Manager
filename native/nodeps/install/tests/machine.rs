//! Installing and removing, against a machine made of a scratch folder and two
//! stand-ins: a registry that is a map, and a person who follows a script.
//!
//! The file system is the real one, with faults that can be switched on, since
//! what matters most here is what is left on disk when a step fails.

use sift_install::args::Mode;
use sift_install::install::{self, installed_version, Request, DESCRIPTION};
use sift_install::layout::{staged, Layout};
use sift_install::payload::{Payload, LICENCE, NOTICES, PROGRAM, UNINSTALLER};
use sift_install::ports::{Disk, Files, Host, Notice, Prompt, Quiet, Shortcut, Tone, Ui, Value};
use sift_install::run::{run, Exit, Outcome, Setup};
use sift_install::uninstall::{self, Left};
use sift_install::{Step, UNINSTALL_KEY};
use std::cell::RefCell;
use std::collections::{BTreeMap, VecDeque};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

// ---- a scratch folder ------------------------------------------------------------

/// A scratch directory that removes itself.
struct Tree(PathBuf);

impl Tree {
    fn new(tag: &str) -> Tree {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!("sift-install-{tag}-{}-{n}", std::process::id()));
        // Left over from a run that was killed: start clean.
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create scratch directory");
        Tree(dir)
    }
}

impl Drop for Tree {
    fn drop(&mut self) {
        // Best effort: a leftover scratch directory is not a test failure.
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Every file under `dir`, as paths relative to it with `/` between the parts.
fn listing(dir: &Path) -> Vec<String> {
    fn walk(root: &Path, dir: &Path, out: &mut Vec<String>) {
        let Ok(entries) = fs::read_dir(dir) else { return };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(root, &path, out);
                // A folder with nothing in it is still something left behind.
                if fs::read_dir(&path).map(|mut d| d.next().is_none()).unwrap_or(false) {
                    out.push(format!("{}/", relative(root, &path)));
                }
            } else {
                out.push(relative(root, &path));
            }
        }
    }
    fn relative(root: &Path, path: &Path) -> String {
        path.strip_prefix(root).unwrap().components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/")
    }
    let mut out = Vec::new();
    walk(dir, dir, &mut out);
    out.sort();
    out
}

// ---- a disk that can be made to fail ---------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Op {
    CreateDir,
    Write,
    /// Matched against the name a file is being given, not the one it has.
    Rename,
    RemoveFile,
    RemoveDir,
}

/// The real disk, with faults that can be switched on and a record of what was
/// asked of it.
#[derive(Default)]
struct Faulty {
    /// Fails every time.
    always: RefCell<Vec<(Op, PathBuf, io::ErrorKind)>>,
    /// Fails the next time, then works.
    once: RefCell<Vec<(Op, PathBuf, io::ErrorKind)>>,
    /// A write to this path stores something else.
    garble: RefCell<Option<PathBuf>>,
    /// Every call that changes something, as "write sift.exe.new".
    log: RefCell<Vec<String>>,
}

impl Faulty {
    fn fail(&self, op: Op, path: &Path, kind: io::ErrorKind) {
        self.always.borrow_mut().push((op, path.to_path_buf(), kind));
    }

    fn fail_once(&self, op: Op, path: &Path, kind: io::ErrorKind) {
        self.once.borrow_mut().push((op, path.to_path_buf(), kind));
    }

    fn check(&self, op: Op, path: &Path, verb: &str) -> io::Result<()> {
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        self.log.borrow_mut().push(format!("{verb} {name}"));
        let mut once = self.once.borrow_mut();
        if let Some(i) = once.iter().position(|(o, p, _)| *o == op && p == path) {
            let (_, _, kind) = once.remove(i);
            return Err(io::Error::new(kind, "injected, once"));
        }
        match self.always.borrow().iter().find(|(o, p, _)| *o == op && p == path) {
            Some((_, _, kind)) => Err(io::Error::new(*kind, "injected")),
            None => Ok(()),
        }
    }

    fn log(&self) -> Vec<String> {
        self.log.borrow().clone()
    }

    fn writes(&self) -> usize {
        self.log.borrow().iter().filter(|line| line.starts_with("write ")).count()
    }
}

impl Files for Faulty {
    fn exists(&self, path: &Path) -> bool {
        Disk.exists(path)
    }

    fn create_dir_all(&self, dir: &Path) -> io::Result<()> {
        self.check(Op::CreateDir, dir, "mkdir")?;
        Disk.create_dir_all(dir)
    }

    fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
        Disk.read(path)
    }

    fn write(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        self.check(Op::Write, path, "write")?;
        if self.garble.borrow().as_deref() == Some(path) {
            let mut wrong = bytes.to_vec();
            wrong[0] ^= 0xff;
            return Disk.write(path, &wrong);
        }
        Disk.write(path, bytes)
    }

    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        self.check(Op::Rename, to, "name")?;
        Disk.rename(from, to)
    }

    fn remove_file(&self, path: &Path) -> io::Result<()> {
        self.check(Op::RemoveFile, path, "delete")?;
        Disk.remove_file(path)
    }

    fn remove_dir(&self, dir: &Path) -> io::Result<()> {
        self.check(Op::RemoveDir, dir, "rmdir")?;
        Disk.remove_dir(dir)
    }
}

// ---- a registry and a Start menu -------------------------------------------------

#[derive(Default)]
struct FakeHost {
    keys: BTreeMap<String, BTreeMap<String, Value>>,
    shortcuts: Vec<Shortcut>,
    /// The operation to refuse: "shortcut", "register", "unregister" or "read".
    refuse: Option<&'static str>,
    log: Vec<&'static str>,
}

impl FakeHost {
    fn refused(&self, what: &'static str) -> io::Result<()> {
        if self.refuse == Some(what) {
            Err(io::Error::new(io::ErrorKind::PermissionDenied, "the host said no"))
        } else {
            Ok(())
        }
    }

    fn value(&self, name: &str) -> Option<&Value> {
        self.keys.get(UNINSTALL_KEY).and_then(|key| key.get(name))
    }

    fn text_of(&self, name: &str) -> String {
        match self.value(name) {
            Some(Value::Text(s)) => s.clone(),
            other => panic!("{name} is {other:?}, not text"),
        }
    }
}

impl Host for FakeHost {
    fn set_values(&mut self, key: &str, values: &[(&str, Value)]) -> io::Result<()> {
        self.log.push("register");
        self.refused("register")?;
        let entry = self.keys.entry(key.to_string()).or_default();
        for (name, value) in values {
            entry.insert((*name).to_string(), value.clone());
        }
        Ok(())
    }

    fn text(&self, key: &str, name: &str) -> io::Result<Option<String>> {
        self.refused("read")?;
        Ok(match self.keys.get(key).and_then(|k| k.get(name)) {
            Some(Value::Text(s)) => Some(s.clone()),
            _ => None,
        })
    }

    fn delete_key(&mut self, key: &str) -> io::Result<bool> {
        self.log.push("unregister");
        self.refused("unregister")?;
        Ok(self.keys.remove(key).is_some())
    }

    fn create_shortcut(&mut self, shortcut: &Shortcut) -> io::Result<()> {
        self.log.push("shortcut");
        self.refused("shortcut")?;
        // A shortcut is a file, and removal deletes it as one.
        fs::write(&shortcut.link, shortcut.target.display().to_string())?;
        self.shortcuts.push(shortcut.clone());
        Ok(())
    }
}

// ---- a person who follows a script -----------------------------------------------

#[derive(Default)]
struct Person {
    /// The answer to "shall I?".
    go_ahead: bool,
    /// The answers to "try again?", in order; none left means no.
    retries: VecDeque<bool>,
    /// Whether to take up an offer.
    take_offer: bool,
    /// The heading of everything shown, each with what kind of thing it was.
    seen: Vec<String>,
    bodies: Vec<String>,
}

impl Person {
    fn who_says_yes() -> Person {
        Person { go_ahead: true, ..Person::default() }
    }
}

impl Ui for Person {
    fn confirm(&mut self, prompt: &Prompt) -> bool {
        self.seen.push(format!("ask: {} [{}]", prompt.heading, prompt.accept));
        self.bodies.push(prompt.body.clone());
        self.go_ahead
    }

    fn retry(&mut self, prompt: &Prompt) -> bool {
        self.seen.push(format!("retry: {} [{}]", prompt.heading, prompt.accept));
        self.bodies.push(prompt.body.clone());
        self.retries.pop_front().unwrap_or(false)
    }

    fn notify(&mut self, notice: &Notice) -> bool {
        let tone = match notice.tone {
            Tone::Plain => "plain",
            Tone::Good => "good",
            Tone::Warning => "warning",
            Tone::Bad => "bad",
        };
        self.seen.push(format!("tell: {} ({tone})", notice.heading));
        self.bodies.push(notice.body.clone());
        notice.offer.is_some() && self.take_offer
    }
}

// ---- the machine -----------------------------------------------------------------

const V1: &[u8] = b"MZ the program, version one";
const V2: &[u8] = b"MZ the program, version two, which is longer";
const MIT: &[u8] = b"MIT License";
const OTHERS: &[u8] = b"the licences of others";
const SETUP_V1: &[u8] = b"MZ the setup program, version one";
const SETUP_V2: &[u8] = b"MZ the setup program, version two";

struct Machine {
    tree: Tree,
    layout: Layout,
    files: Faulty,
    host: FakeHost,
}

impl Machine {
    fn new(tag: &str) -> Machine {
        let tree = Tree::new(tag);
        // The Start menu and the temporary folder exist on any machine. The
        // user's programs folder need not, until something is installed there.
        let (menu, temp) = (tree.0.join("menu"), tree.0.join("temp"));
        fs::create_dir_all(&menu).unwrap();
        fs::create_dir_all(&temp).unwrap();
        let layout = Layout::for_user(&tree.0.join("programs"), &menu, vec![temp]);
        Machine { tree, layout, files: Faulty::default(), host: FakeHost::default() }
    }

    fn install(&mut self, version: &str, program: &[u8], setup: &[u8]) -> Result<install::Installed, install::Aborted> {
        let payload = Payload::new(&[(PROGRAM, program), (LICENCE, MIT), (NOTICES, OTHERS)]).unwrap();
        let request = Request { layout: &self.layout, payload: &payload, version, setup };
        install::install(&request, &self.files, &mut self.host)
    }

    fn uninstall(&mut self) -> Result<uninstall::Removed, sift_install::Failure> {
        uninstall::uninstall(&self.layout, "77", &self.files, &mut self.host)
    }

    /// Everything on the machine, relative to its root.
    fn disk(&self) -> Vec<String> {
        listing(&self.tree.0)
    }

    fn read(&self, name: &str) -> Vec<u8> {
        fs::read(self.layout.file(name)).unwrap_or_else(|e| panic!("{name}: {e}"))
    }

    fn run(&mut self, mode: Mode, payload: Option<&Payload<'_>>, ui: &mut dyn Ui) -> Outcome {
        let setup = Setup { layout: &self.layout, payload, version: "1.2.0", image: SETUP_V1, tag: "77" };
        run(mode, &setup, &self.files, &mut self.host, ui)
    }
}

const EMPTY: [&str; 2] = ["menu/", "temp/"];
const INSTALLED: [&str; 6] = [
    "menu/Sift.lnk",
    "programs/Sift/LICENSE.txt",
    "programs/Sift/THIRD-PARTY-NOTICES.txt",
    "programs/Sift/sift.exe",
    "programs/Sift/uninstall.exe",
    "temp/",
];

// ---- installing ------------------------------------------------------------------

#[test]
fn a_first_install_puts_each_file_in_place_and_then_registers_it() {
    let mut m = Machine::new("first");
    assert_eq!(m.disk(), EMPTY);

    let done = m.install("1.2.0", V1, SETUP_V1).expect("install");
    assert_eq!((done.added, done.replaced, done.unchanged), (4, 0, 0));
    assert_eq!(m.disk(), INSTALLED);
    assert_eq!(m.read(PROGRAM), V1);
    assert_eq!(m.read(LICENCE), MIT);
    assert_eq!(m.read(NOTICES), OTHERS);

    // The program first, the uninstaller last, each written beside its place
    // and then named; the shortcut and the registration only after the files.
    assert_eq!(
        m.files.log(),
        [
            "mkdir Sift",
            "write sift.exe.new",
            "name sift.exe",
            "write LICENSE.txt.new",
            "name LICENSE.txt",
            "write THIRD-PARTY-NOTICES.txt.new",
            "name THIRD-PARTY-NOTICES.txt",
            "write uninstall.exe.new",
            "name uninstall.exe",
        ]
    );
    assert_eq!(m.host.log, ["shortcut", "register"]);
}

#[test]
fn the_setup_program_is_kept_byte_for_byte_as_the_uninstaller() {
    let mut m = Machine::new("uninstaller");
    m.install("1.2.0", V1, SETUP_V1).expect("install");
    assert_eq!(m.read(UNINSTALLER), SETUP_V1);
}

#[test]
fn the_shortcut_starts_the_installed_program_in_its_own_folder() {
    let mut m = Machine::new("shortcut");
    m.install("1.2.0", V1, SETUP_V1).expect("install");
    assert_eq!(
        m.host.shortcuts,
        [Shortcut {
            link: m.layout.shortcut.clone(),
            target: m.layout.program(),
            start_in: m.layout.dir.clone(),
            description: DESCRIPTION.to_string(),
        }]
    );
}

#[test]
fn the_registration_says_what_it_is_where_it_is_and_how_to_remove_it() {
    let mut m = Machine::new("registration");
    m.install("1.2.0", V1, SETUP_V1).expect("install");

    let dir = m.layout.dir.display().to_string();
    let uninstaller = m.layout.uninstaller().display().to_string();
    assert_eq!(m.host.text_of("DisplayName"), "Sift");
    assert_eq!(m.host.text_of("DisplayVersion"), "1.2.0");
    assert_eq!(m.host.text_of("Publisher"), "Sean Shaffer");
    assert_eq!(m.host.text_of("InstallLocation"), dir);
    assert_eq!(m.host.text_of("DisplayIcon"), m.layout.program().display().to_string());
    // Quoted, because the path has a user's name in it.
    assert_eq!(m.host.text_of("UninstallString"), format!("\"{uninstaller}\" --uninstall"));
    assert_eq!(m.host.text_of("QuietUninstallString"), format!("\"{uninstaller}\" --uninstall --quiet"));
    assert!(m.host.text_of("URLInfoAbout").starts_with("https://github.com/"));
    assert_eq!(m.host.value("NoModify"), Some(&Value::Number(1)));
    assert_eq!(m.host.value("NoRepair"), Some(&Value::Number(1)));
    // Kilobytes, rounded up: everything here is well under one.
    assert_eq!(m.host.value("EstimatedSize"), Some(&Value::Number(1)));
    assert_eq!(installed_version(&m.host).as_deref(), Some("1.2.0"));
    // And nothing was written anywhere else in the registry.
    assert_eq!(m.host.keys.keys().collect::<Vec<_>>(), [UNINSTALL_KEY]);
}

#[test]
fn the_size_reported_is_in_kilobytes_rounded_up_and_never_overflows() {
    let layout = Layout::for_user(Path::new("p"), Path::new("s"), Vec::new());
    let size = |bytes: u64| {
        install::registration(&layout, "1.0.0", bytes).into_iter().find(|(name, _)| *name == "EstimatedSize").unwrap().1
    };
    assert_eq!(size(0), Value::Number(0));
    assert_eq!(size(1), Value::Number(1));
    assert_eq!(size(1024), Value::Number(1));
    assert_eq!(size(1025), Value::Number(2));
    assert_eq!(size(4_300_000), Value::Number(4200));
    assert_eq!(size(u64::MAX), Value::Number(u32::MAX));
}

#[test]
fn installing_the_same_thing_again_writes_nothing() {
    let mut m = Machine::new("again");
    m.install("1.2.0", V1, SETUP_V1).expect("first");
    let writes = m.files.writes();

    // This is what lets the same version be installed while Sift is running,
    // and lets the installed uninstaller be run as a setup program: it finds
    // itself in place and does not try to overwrite the program it is.
    let done = m.install("1.2.0", V1, SETUP_V1).expect("second");
    assert_eq!((done.added, done.replaced, done.unchanged), (0, 0, 4));
    assert_eq!(m.files.writes(), writes, "nothing was written the second time");
    assert_eq!(m.disk(), INSTALLED);
}

#[test]
fn an_update_replaces_what_differs_and_leaves_the_rest() {
    let mut m = Machine::new("update");
    m.install("1.1.0", V1, SETUP_V1).expect("first");
    let done = m.install("1.2.0", V2, SETUP_V2).expect("update");

    // The program and the uninstaller differ; the two licences do not.
    assert_eq!((done.added, done.replaced, done.unchanged), (0, 2, 2));
    assert_eq!(m.read(PROGRAM), V2);
    assert_eq!(m.read(UNINSTALLER), SETUP_V2);
    assert_eq!(m.host.text_of("DisplayVersion"), "1.2.0");
    assert_eq!(m.disk(), INSTALLED, "and nothing staged is left beside them");
}

#[test]
fn a_file_is_read_back_before_it_replaces_anything() {
    let mut m = Machine::new("readback");
    m.install("1.1.0", V1, SETUP_V1).expect("first");
    // The disk stores something other than what it was given.
    *m.files.garble.borrow_mut() = Some(staged(&m.layout.program()));

    let aborted = m.install("1.2.0", V2, SETUP_V2).expect_err("the write was bad");
    assert_eq!(aborted.failure.step, Step::Write);
    assert_eq!(aborted.failure.cause.kind(), io::ErrorKind::InvalidData);
    assert!(aborted.failure.target.ends_with("sift.exe"), "{}", aborted.failure.target);
    // The program that was there is untouched, and the bad copy is gone.
    assert_eq!(m.read(PROGRAM), V1);
    assert_eq!(m.read(UNINSTALLER), SETUP_V1);
    assert_eq!(m.host.text_of("DisplayVersion"), "1.1.0");
    assert_eq!(m.disk(), INSTALLED);
}

#[test]
fn a_program_that_is_in_use_stops_the_install_before_anything_changes() {
    let mut m = Machine::new("inuse");
    m.install("1.1.0", V1, SETUP_V1).expect("first");
    let before = m.files.log().len();
    // Windows will not let a running program be replaced.
    m.files.fail(Op::Rename, &m.layout.program(), io::ErrorKind::PermissionDenied);

    let aborted = m.install("1.2.0", V2, SETUP_V2).expect_err("in use");
    assert!(aborted.failure.in_use());
    assert!(aborted.stuck.is_empty());
    assert_eq!(m.read(PROGRAM), V1);
    assert_eq!(m.read(UNINSTALLER), SETUP_V1, "the uninstaller was not reached");
    assert_eq!(m.host.text_of("DisplayVersion"), "1.1.0");
    assert_eq!(m.disk(), INSTALLED);
    // It was the first file tried, and nothing after it was.
    assert_eq!(m.files.log()[before..], ["mkdir Sift", "write sift.exe.new", "name sift.exe", "delete sift.exe.new"]);
    assert_eq!(m.host.log, ["shortcut", "register"], "only the first install reached the host");
}

#[test]
fn a_first_install_that_fails_leaves_the_machine_as_it_found_it() {
    // Whichever step fails, what had been added by then is taken back.
    type Break = fn(&mut Machine);
    let breaks: [(&str, Step, Break); 6] = [
        ("the folder", Step::Folder, |m| m.files.fail(Op::CreateDir, &m.layout.dir, io::ErrorKind::PermissionDenied)),
        ("the program", Step::Write, |m| {
            m.files.fail(Op::Write, &staged(&m.layout.program()), io::ErrorKind::StorageFull);
        }),
        ("a licence", Step::Write, |m| m.files.fail(Op::Rename, &m.layout.file(NOTICES), io::ErrorKind::Other)),
        ("the uninstaller", Step::Write, |m| {
            m.files.fail(Op::Write, &staged(&m.layout.uninstaller()), io::ErrorKind::StorageFull);
        }),
        ("the shortcut", Step::Shortcut, |m| m.host.refuse = Some("shortcut")),
        ("the registration", Step::Register, |m| m.host.refuse = Some("register")),
    ];
    for (what, step, break_it) in breaks {
        let mut m = Machine::new("undo");
        break_it(&mut m);
        let aborted = m.install("1.2.0", V1, SETUP_V1).expect_err(what);
        assert_eq!(aborted.failure.step, step, "{what}");
        assert!(aborted.stuck.is_empty(), "{what}: {:?}", aborted.stuck);
        assert_eq!(m.disk(), EMPTY, "{what}: something was left behind");
        assert!(m.host.keys.is_empty(), "{what}: it was registered anyway");
    }
}

#[test]
fn taking_back_a_failed_install_removes_only_the_folders_it_made() {
    let mut m = Machine::new("folders");
    // The programs folder is there already, with another program in it.
    fs::create_dir_all(m.tree.0.join("programs/Other")).unwrap();
    m.host.refuse = Some("register");
    m.install("1.2.0", V1, SETUP_V1).expect_err("registration refused");
    assert_eq!(m.disk(), ["menu/", "programs/Other/", "temp/"]);

    // And if it was there and empty, it is still there and empty.
    let mut m = Machine::new("folders-empty");
    fs::create_dir_all(m.tree.0.join("programs")).unwrap();
    m.host.refuse = Some("register");
    m.install("1.2.0", V1, SETUP_V1).expect_err("registration refused");
    assert_eq!(m.disk(), ["menu/", "programs/", "temp/"]);
}

#[test]
fn taking_back_a_failed_install_spares_what_was_already_there() {
    let mut m = Machine::new("spare");
    // The folder exists, with someone's file in it and an old licence of ours.
    fs::create_dir_all(&m.layout.dir).unwrap();
    fs::write(m.layout.file("notes.txt"), b"mine").unwrap();
    fs::write(m.layout.file(LICENCE), b"an older licence").unwrap();
    m.host.refuse = Some("register");

    let aborted = m.install("1.2.0", V1, SETUP_V1).expect_err("registration refused");
    assert_eq!(aborted.failure.step, Step::Register);
    // What this attempt added is gone. What it replaced stays replaced. What
    // was never its own is exactly as it was, and so the folder stays too.
    assert_eq!(m.disk(), ["menu/", "programs/Sift/LICENSE.txt", "programs/Sift/notes.txt", "temp/"]);
    assert_eq!(fs::read(m.layout.file("notes.txt")).unwrap(), b"mine");
    assert_eq!(m.read(LICENCE), MIT);
}

#[test]
fn a_failed_update_does_not_take_the_working_install_away() {
    let mut m = Machine::new("failed-update");
    m.install("1.1.0", V1, SETUP_V1).expect("first");
    m.host.refuse = Some("register");

    let aborted = m.install("1.2.0", V2, SETUP_V2).expect_err("registration refused");
    assert_eq!(aborted.failure.step, Step::Register);
    // Nothing was added, so nothing is removed: the program is still there,
    // still has its shortcut, and is still listed, under the old version.
    assert_eq!(m.disk(), INSTALLED);
    assert_eq!(m.host.text_of("DisplayVersion"), "1.1.0");
    assert_eq!(m.read(PROGRAM), V2, "what was replaced stays replaced");
}

#[test]
fn what_cannot_be_taken_back_is_named() {
    let mut m = Machine::new("stuck");
    m.host.refuse = Some("register");
    // The licence can be written but, afterwards, not deleted.
    m.files.fail(Op::RemoveFile, &m.layout.file(LICENCE), io::ErrorKind::PermissionDenied);

    let aborted = m.install("1.2.0", V1, SETUP_V1).expect_err("registration refused");
    assert_eq!(aborted.stuck, [m.layout.file(LICENCE)]);
    // The rest went. The folder stays, because it is not empty, and so does
    // the one above it.
    assert_eq!(m.disk(), ["menu/", "programs/Sift/LICENSE.txt", "temp/"]);
}

// ---- removing --------------------------------------------------------------------

#[test]
fn removing_takes_away_everything_that_was_installed() {
    let mut m = Machine::new("remove");
    m.install("1.2.0", V1, SETUP_V1).expect("install");

    let removed = m.uninstall().expect("uninstall");
    assert!(removed.anything);
    assert!(removed.left.is_empty(), "{:?}", removed.left);
    assert!(m.host.keys.is_empty());
    // Sift's folder is gone. The user's programs folder stays, though the
    // install created it: it is a folder Windows defines for every program
    // installed this way, and by now it may not be only Sift that knows it.
    assert_eq!(m.disk(), ["menu/", "programs/", "temp/"]);
}

#[test]
fn removing_takes_the_program_first_and_the_uninstaller_last() {
    let mut m = Machine::new("order");
    m.install("1.2.0", V1, SETUP_V1).expect("install");
    let before = m.files.log().len();
    m.uninstall().expect("uninstall");

    let log = m.files.log()[before..].to_vec();
    assert_eq!(log.first().map(String::as_str), Some("delete sift.exe"));
    assert_eq!(log[log.len() - 2..], ["delete uninstall.exe", "rmdir Sift"]);
    // Every delete is of one named file. There is no other kind.
    for line in &log[..log.len() - 1] {
        assert!(line.starts_with("delete "), "{line}");
    }
}

#[test]
fn removing_leaves_what_is_not_sifts_and_says_the_folder_stayed() {
    let mut m = Machine::new("foreign");
    m.install("1.2.0", V1, SETUP_V1).expect("install");
    fs::write(m.layout.file("notes.txt"), b"mine").unwrap();
    fs::create_dir_all(m.layout.file("saved")).unwrap();
    fs::write(m.layout.file("saved").join("sift.exe"), b"a copy someone kept").unwrap();

    let removed = m.uninstall().expect("uninstall");
    assert!(removed.anything);
    assert_eq!(m.disk(), ["menu/", "programs/Sift/notes.txt", "programs/Sift/saved/sift.exe", "temp/"]);
    assert_eq!(fs::read(m.layout.file("notes.txt")).unwrap(), b"mine");
    match removed.left.as_slice() {
        [Left::Folder { path, .. }] => assert_eq!(path, &m.layout.dir),
        other => panic!("expected only the folder to be reported, got {other:?}"),
    }
    assert!(m.host.keys.is_empty(), "it is no longer listed as installed");
}

#[test]
fn a_program_that_is_in_use_stops_the_removal_before_anything_else_goes() {
    let mut m = Machine::new("remove-inuse");
    m.install("1.2.0", V1, SETUP_V1).expect("install");
    let before = m.files.log().len();
    m.files.fail(Op::RemoveFile, &m.layout.program(), io::ErrorKind::PermissionDenied);

    let failure = m.uninstall().expect_err("in use");
    assert_eq!(failure.step, Step::Remove);
    assert!(failure.in_use());
    // Still whole, still listed, still on the Start menu.
    assert_eq!(m.disk(), INSTALLED);
    assert_eq!(m.host.text_of("DisplayVersion"), "1.2.0");
    assert_eq!(m.files.log()[before..], ["delete sift.exe"]);
    assert_eq!(m.host.log, ["shortcut", "register"]);
}

#[test]
fn an_uninstaller_that_cannot_delete_itself_moves_out_and_the_folder_goes() {
    let mut m = Machine::new("self");
    m.install("1.2.0", V1, SETUP_V1).expect("install");
    // A running program can be moved but not deleted.
    m.files.fail(Op::RemoveFile, &m.layout.uninstaller(), io::ErrorKind::PermissionDenied);

    let removed = m.uninstall().expect("uninstall");
    let moved_to = m.layout.scratch[0].join("sift-uninstall-77.tmp");
    match removed.left.as_slice() {
        [Left::Moved { to }] => assert_eq!(to, &moved_to),
        other => panic!("expected the uninstaller to have moved, got {other:?}"),
    }
    assert_eq!(fs::read(&moved_to).unwrap(), SETUP_V1);
    assert_eq!(m.disk(), ["menu/", "programs/", "temp/sift-uninstall-77.tmp"]);
    assert!(m.host.keys.is_empty());
}

#[test]
fn it_tries_each_place_it_might_move_to_in_turn() {
    let mut m = Machine::new("places");
    let second = m.tree.0.join("temp2");
    fs::create_dir_all(&second).unwrap();
    // The first is on another drive, as far as renaming is concerned.
    m.layout.scratch = vec![m.tree.0.join("nowhere"), second.clone()];
    m.install("1.2.0", V1, SETUP_V1).expect("install");
    m.files.fail(Op::RemoveFile, &m.layout.uninstaller(), io::ErrorKind::PermissionDenied);

    let removed = m.uninstall().expect("uninstall");
    match removed.left.as_slice() {
        [Left::Moved { to }] => assert_eq!(to, &second.join("sift-uninstall-77.tmp")),
        other => panic!("{other:?}"),
    }
    assert!(!m.layout.dir.exists());
}

#[test]
fn with_nowhere_to_move_to_the_uninstaller_stays_and_is_reported() {
    let mut m = Machine::new("nowhere");
    m.layout.scratch = vec![m.tree.0.join("nowhere")];
    m.install("1.2.0", V1, SETUP_V1).expect("install");
    m.files.fail(Op::RemoveFile, &m.layout.uninstaller(), io::ErrorKind::PermissionDenied);

    let removed = m.uninstall().expect("everything else still goes");
    assert_eq!(m.disk(), ["menu/", "programs/Sift/uninstall.exe", "temp/"]);
    assert!(m.host.keys.is_empty());
    match removed.left.as_slice() {
        [Left::File { path, .. }, Left::Folder { path: folder, .. }] => {
            assert_eq!(path, &m.layout.uninstaller());
            assert_eq!(folder, &m.layout.dir);
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn what_an_interrupted_install_left_staged_is_removed_too() {
    let mut m = Machine::new("staged");
    m.install("1.2.0", V1, SETUP_V1).expect("install");
    for name in [PROGRAM, LICENCE, NOTICES, UNINSTALLER] {
        fs::write(staged(&m.layout.file(name)), b"half").unwrap();
    }
    let removed = m.uninstall().expect("uninstall");
    assert!(removed.left.is_empty(), "{:?}", removed.left);
    assert_eq!(m.disk(), ["menu/", "programs/", "temp/"]);
}

#[test]
fn a_registry_that_refuses_leaves_the_uninstaller_so_it_can_be_run_again() {
    let mut m = Machine::new("unregister");
    m.install("1.2.0", V1, SETUP_V1).expect("install");
    m.host.refuse = Some("unregister");

    let failure = m.uninstall().expect_err("the entry could not be removed");
    assert_eq!(failure.step, Step::Unregister);
    assert!(!failure.in_use());
    assert_eq!(m.disk(), ["menu/", "programs/Sift/uninstall.exe", "temp/"]);

    // And running it again, once the registry relents, finishes the job.
    m.host.refuse = None;
    let removed = m.uninstall().expect("second attempt");
    assert!(removed.anything && removed.left.is_empty());
    assert_eq!(m.disk(), ["menu/", "programs/", "temp/"]);
}

#[test]
fn removing_from_a_machine_without_sift_touches_nothing() {
    let mut m = Machine::new("absent");
    // Someone else's program is in the programs folder, and a shortcut to it.
    fs::create_dir_all(m.tree.0.join("programs/Other")).unwrap();
    fs::write(m.tree.0.join("programs/Other/sift.exe"), b"not ours").unwrap();
    fs::write(m.tree.0.join("menu/Other.lnk"), b"x").unwrap();
    m.host.keys.entry(r"Software\Other".to_string()).or_default().insert("x".into(), Value::Number(1));
    let before = m.disk();

    let removed = m.uninstall().expect("nothing to do");
    assert!(!removed.anything);
    assert!(removed.left.is_empty());
    assert_eq!(m.disk(), before);
    assert_eq!(m.host.keys.len(), 1, "another program's key is still there");
}

// ---- the conversation ------------------------------------------------------------

fn payload() -> Payload<'static> {
    Payload::new(&[(PROGRAM, V1), (LICENCE, MIT)]).unwrap()
}

#[test]
fn a_person_is_asked_then_told_and_may_start_sift() {
    let mut m = Machine::new("ask");
    let mut person = Person { take_offer: true, ..Person::who_says_yes() };
    let outcome = m.run(Mode::Install, Some(&payload()), &mut person);
    assert_eq!(outcome, Outcome { exit: Exit::Done, open: true });
    assert_eq!(person.seen, ["ask: Install Sift 1.2.0? [Install]", "tell: Sift 1.2.0 is installed. (good)"]);
    assert!(person.bodies[0].contains(&m.layout.dir.display().to_string()));
    assert!(m.layout.program().exists());

    // Not taking the offer is the other answer, and it is still a success.
    let mut person = Person::who_says_yes();
    assert_eq!(m.run(Mode::Install, Some(&payload()), &mut person), Outcome { exit: Exit::Done, open: false });
    assert_eq!(person.seen[0], "ask: Install Sift 1.2.0 again? [Install]");
    assert!(person.bodies[1].starts_with("Every file was already in place."), "{}", person.bodies[1]);
}

#[test]
fn saying_no_changes_nothing() {
    let mut m = Machine::new("no");
    let mut person = Person::default();
    assert_eq!(m.run(Mode::Install, Some(&payload()), &mut person), Outcome { exit: Exit::Cancelled, open: false });
    assert_eq!(person.seen, ["ask: Install Sift 1.2.0? [Install]"]);
    assert_eq!(m.disk(), EMPTY);
    assert!(m.host.keys.is_empty());
    assert!(m.files.log().is_empty(), "the disk was not written to: {:?}", m.files.log());

    // The same for removing.
    m.install("1.2.0", V1, SETUP_V1).expect("install");
    let mut person = Person::default();
    assert_eq!(m.run(Mode::Uninstall, None, &mut person), Outcome { exit: Exit::Cancelled, open: false });
    assert_eq!(person.seen, ["ask: Remove Sift 1.2.0? [Remove]"]);
    assert_eq!(m.disk(), INSTALLED);
}

#[test]
fn the_question_names_the_version_already_installed() {
    let mut m = Machine::new("versions");
    m.install("1.1.0", V1, SETUP_V1).expect("older");
    let mut person = Person::default();
    m.run(Mode::Install, Some(&payload()), &mut person);
    assert_eq!(person.seen, ["ask: Update Sift 1.1.0 to 1.2.0? [Update]"]);

    m.install("1.10.0", V1, SETUP_V1).expect("newer");
    let mut person = Person::default();
    m.run(Mode::Install, Some(&payload()), &mut person);
    assert_eq!(person.seen, ["ask: Replace Sift 1.10.0 with the older 1.2.0? [Replace]"]);
}

#[test]
fn when_sift_is_running_the_person_can_close_it_and_try_again() {
    let mut m = Machine::new("retry");
    m.install("1.1.0", V2, SETUP_V2).expect("first");
    m.files.fail_once(Op::Rename, &m.layout.program(), io::ErrorKind::PermissionDenied);

    let mut person = Person { retries: VecDeque::from([true]), ..Person::who_says_yes() };
    assert_eq!(m.run(Mode::Install, Some(&payload()), &mut person).exit, Exit::Done);
    assert_eq!(
        person.seen,
        [
            "ask: Update Sift 1.1.0 to 1.2.0? [Update]",
            "retry: Sift seems to be running. [Try again]",
            "tell: Sift 1.2.0 is installed. (good)",
        ]
    );
    assert!(person.bodies[1].ends_with("Nothing has been changed."), "{}", person.bodies[1]);
    assert_eq!(m.read(PROGRAM), V1);

    // Removing asks the same way.
    m.files.fail_once(Op::RemoveFile, &m.layout.program(), io::ErrorKind::PermissionDenied);
    let mut person = Person { retries: VecDeque::from([true]), ..Person::who_says_yes() };
    assert_eq!(m.run(Mode::Uninstall, None, &mut person).exit, Exit::Done);
    assert_eq!(
        person.seen,
        [
            "ask: Remove Sift 1.2.0? [Remove]",
            "retry: Sift seems to be running. [Try again]",
            "tell: Sift has been removed. (good)",
        ]
    );
}

#[test]
fn giving_up_on_a_running_sift_is_a_failure_and_leaves_it_installed() {
    let mut m = Machine::new("giveup");
    m.install("1.1.0", V2, SETUP_V2).expect("first");
    m.files.fail(Op::Rename, &m.layout.program(), io::ErrorKind::PermissionDenied);

    // Tries twice more, then stops.
    let mut person = Person { retries: VecDeque::from([true, true, false]), ..Person::who_says_yes() };
    assert_eq!(m.run(Mode::Install, Some(&payload()), &mut person), Outcome { exit: Exit::Failed, open: false });
    assert_eq!(person.seen.iter().filter(|s| s.starts_with("retry: ")).count(), 3);
    assert_eq!(m.read(PROGRAM), V2);
    assert_eq!(m.host.text_of("DisplayVersion"), "1.1.0");
}

#[test]
fn a_file_other_than_the_program_being_in_use_is_not_blamed_on_sift() {
    let mut m = Machine::new("otherfile");
    m.install("1.1.0", V2, SETUP_V2).expect("first");
    fs::write(m.layout.file(LICENCE), b"an older licence").unwrap();
    m.files.fail(Op::Rename, &m.layout.file(LICENCE), io::ErrorKind::PermissionDenied);

    let mut person = Person::who_says_yes();
    assert_eq!(m.run(Mode::Install, Some(&payload()), &mut person).exit, Exit::Failed);
    assert_eq!(person.seen[1], "retry: A file is in use. [Try again]");
    // By then the program has been replaced, so it does not say otherwise.
    assert!(!person.bodies[1].contains("Nothing has been changed"), "{}", person.bodies[1]);
    assert_eq!(m.read(PROGRAM), V1);
}

#[test]
fn a_failure_nobody_can_fix_on_the_spot_is_reported_once_and_not_retried() {
    let mut m = Machine::new("fatal");
    m.files.fail(Op::Write, &staged(&m.layout.program()), io::ErrorKind::StorageFull);
    let mut person = Person { retries: VecDeque::from([true, true]), ..Person::who_says_yes() };
    assert_eq!(m.run(Mode::Install, Some(&payload()), &mut person).exit, Exit::Failed);
    assert_eq!(person.seen, ["ask: Install Sift 1.2.0? [Install]", "tell: Sift could not be installed. (bad)"]);
    assert!(person.bodies[1].ends_with("What this attempt had added has been removed again."), "{}", person.bodies[1]);
    assert_eq!(m.disk(), EMPTY);
}

#[test]
fn a_setup_built_without_a_program_refuses_to_install_but_can_remove() {
    let mut m = Machine::new("stub");
    let mut person = Person::who_says_yes();
    assert_eq!(m.run(Mode::Install, None, &mut person), Outcome { exit: Exit::Failed, open: false });
    assert_eq!(person.seen, ["tell: This copy of Sift Setup carries no program. (bad)"]);
    assert_eq!(m.disk(), EMPTY);

    m.install("1.2.0", V1, SETUP_V1).expect("install");
    let mut person = Person::who_says_yes();
    assert_eq!(m.run(Mode::Uninstall, None, &mut person).exit, Exit::Done);
    assert_eq!(m.disk(), ["menu/", "programs/", "temp/"]);
}

#[test]
fn removing_when_nothing_is_installed_says_so_and_succeeds() {
    let mut m = Machine::new("notinstalled");
    let mut person = Person::who_says_yes();
    assert_eq!(m.run(Mode::Uninstall, None, &mut person), Outcome { exit: Exit::Done, open: false });
    // Not even asked: there is nothing to agree to.
    assert_eq!(person.seen, ["tell: Sift is not installed. (plain)"]);
    assert!(m.files.log().is_empty(), "{:?}", m.files.log());
}

#[test]
fn a_program_with_no_entry_in_the_list_can_still_be_removed() {
    // The files are there but the registry entry is not: a half-removed
    // install, or one whose entry was cleaned away by something else.
    let mut m = Machine::new("orphan");
    m.install("1.2.0", V1, SETUP_V1).expect("install");
    m.host.keys.clear();

    let mut person = Person::who_says_yes();
    assert_eq!(m.run(Mode::Uninstall, None, &mut person).exit, Exit::Done);
    assert_eq!(person.seen[0], "ask: Remove Sift? [Remove]");
    assert_eq!(m.disk(), ["menu/", "programs/", "temp/"]);
}

#[test]
fn a_registry_that_cannot_be_read_does_not_stop_an_install() {
    let mut m = Machine::new("unreadable");
    m.host.refuse = Some("read");
    let mut person = Person::who_says_yes();
    assert_eq!(m.run(Mode::Install, Some(&payload()), &mut person).exit, Exit::Done);
    // It could not tell that anything was there, so it asked as for a first one.
    assert_eq!(person.seen[0], "ask: Install Sift 1.2.0? [Install]");
}

#[test]
fn quietly_it_asks_nothing_prints_one_report_and_never_retries() {
    let mut m = Machine::new("quiet");
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let outcome = m.run(Mode::Install, Some(&payload()), &mut Quiet { out: &mut out, err: &mut err });
    assert_eq!(outcome, Outcome { exit: Exit::Done, open: false });
    let text = String::from_utf8(out).unwrap();
    assert!(text.starts_with("Sift 1.2.0 is installed.\n"), "{text}");
    assert!(err.is_empty());
    assert!(m.layout.program().exists());

    // In use: said once, on the error stream, and it stops.
    m.files.fail(Op::RemoveFile, &m.layout.program(), io::ErrorKind::PermissionDenied);
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let outcome = m.run(Mode::Uninstall, None, &mut Quiet { out: &mut out, err: &mut err });
    assert_eq!(outcome.exit, Exit::Failed);
    assert!(out.is_empty(), "{}", String::from_utf8_lossy(&out));
    let text = String::from_utf8(err).unwrap();
    assert!(text.starts_with("Sift seems to be running.\n"), "{text}");
    assert_eq!(text.matches("Sift seems to be running.").count(), 1, "{text}");
    assert!(m.layout.program().exists());

    // And once it can be removed, quietly removing reports that.
    m.files.always.borrow_mut().clear();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    assert_eq!(m.run(Mode::Uninstall, None, &mut Quiet { out: &mut out, err: &mut err }).exit, Exit::Done);
    assert_eq!(String::from_utf8(out).unwrap(), "Sift has been removed.\n");
    assert!(err.is_empty());
}

#[test]
fn the_plan_reports_what_is_installed_now_without_changing_it() {
    let mut m = Machine::new("plan");
    let p = payload();
    let text = {
        let setup = Setup { layout: &m.layout, payload: Some(&p), version: "1.2.0", image: SETUP_V1, tag: "1" };
        sift_install::run::plan(Mode::Install, &setup, &m.host, "none")
    };
    assert!(text.contains("  installed:  no\n"), "{text}");
    assert_eq!(m.disk(), EMPTY);

    m.install("1.1.0", V1, SETUP_V1).expect("install");
    let setup = Setup { layout: &m.layout, payload: Some(&p), version: "1.2.0", image: SETUP_V1, tag: "1" };
    let text = sift_install::run::plan(Mode::Install, &setup, &m.host, "none");
    assert!(text.contains("  installed:  Sift 1.1.0\n"), "{text}");
    let text = sift_install::run::plan(Mode::Uninstall, &setup, &m.host, "none");
    assert!(text.starts_with("Sift setup: what it would remove."), "{text}");
    assert!(text.contains("  installed:  Sift 1.1.0\n"), "{text}");
    assert_eq!(m.disk(), INSTALLED, "saying what would be removed removes nothing");
}

// ---- the real disk ---------------------------------------------------------------

#[test]
fn the_real_disk_does_what_the_port_says() {
    let tree = Tree::new("disk");
    let dir = tree.0.join("a").join("b");
    let file = dir.join("f.bin");
    assert!(!Disk.exists(&dir));
    Disk.create_dir_all(&dir).unwrap();
    assert!(Disk.exists(&dir));

    assert_eq!(Disk.read(&file).unwrap_err().kind(), io::ErrorKind::NotFound);
    Disk.write(&file, b"one").unwrap();
    Disk.write(&file, b"two!").unwrap();
    assert_eq!(Disk.read(&file).unwrap(), b"two!");

    // Renaming replaces what is there, on every system this runs on.
    let other = dir.join("g.bin");
    Disk.write(&other, b"older").unwrap();
    Disk.rename(&file, &other).unwrap();
    assert!(!Disk.exists(&file));
    assert_eq!(Disk.read(&other).unwrap(), b"two!");

    // A folder with something in it is not removed.
    assert!(Disk.remove_dir(&dir).is_err());
    assert!(Disk.exists(&other));
    Disk.remove_file(&other).unwrap();
    assert_eq!(Disk.remove_file(&other).unwrap_err().kind(), io::ErrorKind::NotFound);
    Disk.remove_dir(&dir).unwrap();
    assert!(!Disk.exists(&dir));
    assert_eq!(Disk.remove_dir(&dir).unwrap_err().kind(), io::ErrorKind::NotFound);
}

#[test]
fn installing_and_removing_on_the_real_disk_leaves_nothing() {
    let m = Machine::new("real");
    let mut host = FakeHost::default();
    let p = Payload::new(&[(PROGRAM, V1), (LICENCE, MIT), (NOTICES, OTHERS)]).unwrap();
    let request = Request { layout: &m.layout, payload: &p, version: "1.2.0", setup: SETUP_V1 };
    install::install(&request, &Disk, &mut host).expect("install");
    assert_eq!(m.disk(), INSTALLED);
    let removed = uninstall::uninstall(&m.layout, "9", &Disk, &mut host).expect("uninstall");
    assert!(removed.left.is_empty(), "{:?}", removed.left);
    assert_eq!(m.disk(), ["menu/", "programs/", "temp/"]);
}
