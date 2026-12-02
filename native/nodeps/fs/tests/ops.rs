//! File operations against a real directory tree.
//!
//! Every test makes its own scratch folder, does something to it with
//! `ops::run`, and then looks at the disk. The claims worth most are the ones
//! about what is *not* done: nothing replaced, nothing followed through a
//! link, nothing removed that was not copied first.

use sift_core::ops::{NameError, OpError, Outcome, Progress, Request, TransferKind};
use sift_core::ports::Cancel;
use sift_fs::ops::{rename_checked, run, run_every, RenameFn};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, SystemTime};

/// A scratch directory that removes itself.
struct Tree(PathBuf);

impl Tree {
    fn new(tag: &str) -> Tree {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!("sift-ops-{tag}-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create scratch directory");
        Tree(dir)
    }

    fn at(&self, rel: &str) -> PathBuf {
        self.0.join(rel)
    }

    fn file(&self, rel: &str, bytes: &[u8]) -> PathBuf {
        let p = self.at(rel);
        if let Some(parent) = p.parent() {
            fs::create_dir_all(parent).expect("create parent");
        }
        fs::write(&p, bytes).expect("write file");
        p
    }

    fn dir(&self, rel: &str) -> PathBuf {
        let p = self.at(rel);
        fs::create_dir_all(&p).expect("create directory");
        p
    }

    fn read(&self, rel: &str) -> String {
        String::from_utf8(fs::read(self.at(rel)).unwrap_or_else(|e| panic!("read {rel}: {e}"))).expect("text")
    }

    /// Everything under the scratch folder, as sorted relative paths with `/`,
    /// folders ending in `/`.
    fn listing(&self) -> Vec<String> {
        fn walk(root: &Path, dir: &Path, out: &mut Vec<String>) {
            for entry in fs::read_dir(dir).expect("read scratch").flatten() {
                let path = entry.path();
                let rel = path.strip_prefix(root).expect("inside").to_string_lossy().replace('\\', "/");
                let kind = entry.file_type().expect("file type");
                if kind.is_dir() {
                    out.push(format!("{rel}/"));
                    walk(root, &path, out);
                } else if kind.is_symlink() {
                    out.push(format!("{rel}@"));
                } else {
                    out.push(rel);
                }
            }
        }
        let mut out = Vec::new();
        walk(&self.0, &self.0, &mut out);
        out.sort();
        out
    }

    /// The part of [`Tree::listing`] that is inside the folder `dir`.
    fn inside(&self, dir: &str) -> Vec<String> {
        let prefix = format!("{dir}/");
        self.listing().into_iter().filter(|p| p.starts_with(&prefix) && *p != prefix).collect()
    }
}

impl Drop for Tree {
    fn drop(&mut self) {
        // Windows will not remove a read-only file; some tests make one.
        fn unlock(dir: &Path) {
            for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
                let path = entry.path();
                if let Ok(meta) = fs::symlink_metadata(&path) {
                    if meta.is_dir() {
                        unlock(&path);
                    }
                    let mut p = meta.permissions();
                    if p.readonly() && !meta.file_type().is_symlink() {
                        #[allow(clippy::permissions_set_readonly_false)]
                        p.set_readonly(false);
                        let _ = fs::set_permissions(&path, p);
                    }
                }
            }
        }
        unlock(&self.0);
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn go(request: &Request) -> Outcome {
    run(request, rename_checked, &Cancel::new(), &mut |_| {})
}

fn copy(sources: &[PathBuf], dest: &Path) -> Outcome {
    go(&Request::Transfer { kind: TransferKind::Copy, sources: sources.to_vec(), dest: dest.to_path_buf() })
}

fn move_to(sources: &[PathBuf], dest: &Path) -> Outcome {
    go(&Request::Transfer { kind: TransferKind::Move, sources: sources.to_vec(), dest: dest.to_path_buf() })
}

/// A rename that always says the two names are on different drives, which is
/// how the copy-then-remove path is reached on a machine with one drive.
fn other_drive(_from: &Path, _to: &Path) -> io::Result<()> {
    Err(io::Error::from(io::ErrorKind::CrossesDevices))
}

fn move_across(sources: &[PathBuf], dest: &Path) -> Outcome {
    let request =
        Request::Transfer { kind: TransferKind::Move, sources: sources.to_vec(), dest: dest.to_path_buf() };
    run(&request, other_drive as RenameFn, &Cancel::new(), &mut |_| {})
}

fn clean(out: &Outcome) {
    assert_eq!((out.failed, out.cancelled), (0, false), "{:?}", out.failures);
}

// ---- new folder ----------------------------------------------------------------

#[test]
fn a_new_folder_takes_its_name_or_the_next_free_one() {
    let t = Tree::new("mkdir");
    let request = Request::NewFolder { dir: t.at(""), name: "New folder".into() };
    let first = go(&request);
    clean(&first);
    assert_eq!(first.created, vec![t.at("New folder")]);
    let second = go(&request);
    assert_eq!(second.created, vec![t.at("New folder (2)")]);
    // A file in the way counts as much as a folder.
    t.file("New folder (3)", b"a file");
    let third = go(&request);
    assert_eq!(third.created, vec![t.at("New folder (4)")]);
    assert_eq!(t.listing(), ["New folder (2)/", "New folder (3)", "New folder (4)/", "New folder/"]);
    assert_eq!(t.read("New folder (3)"), "a file");
}

#[test]
fn a_new_folder_is_not_made_with_a_name_that_cannot_be_used() {
    let t = Tree::new("mkdir-bad");
    for name in ["", "..", "a/b"] {
        let out = go(&Request::NewFolder { dir: t.at(""), name: name.into() });
        assert!(matches!(out.failures.as_slice(), [OpError::BadName { .. }]), "{name:?}: {:?}", out.failures);
        assert!(out.created.is_empty());
    }
    assert!(t.listing().is_empty());

    let out = go(&Request::NewFolder { dir: t.at("no/such/place"), name: "x".into() });
    assert!(matches!(out.failures.as_slice(), [OpError::NotFound { .. }]), "{:?}", out.failures);
}

// ---- rename --------------------------------------------------------------------

#[test]
fn renaming_gives_the_new_name_and_keeps_the_contents() {
    let t = Tree::new("rename");
    let a = t.file("a.txt", b"alpha");
    let out = go(&Request::Rename { path: a, to: "b.txt".into() });
    clean(&out);
    assert_eq!(out.created, vec![t.at("b.txt")]);
    assert_eq!(t.listing(), ["b.txt"]);
    assert_eq!(t.read("b.txt"), "alpha");

    let d = t.dir("folder");
    t.file("folder/inside.txt", b"x");
    clean(&go(&Request::Rename { path: d, to: "renamed".into() }));
    assert_eq!(t.listing(), ["b.txt", "renamed/", "renamed/inside.txt"]);
}

#[test]
fn renaming_onto_a_name_that_is_taken_is_refused_and_both_survive() {
    let t = Tree::new("rename-taken");
    let a = t.file("a.txt", b"alpha");
    t.file("b.txt", b"beta");
    t.dir("c");
    for taken in ["b.txt", "c"] {
        let out = go(&Request::Rename { path: a.clone(), to: taken.into() });
        assert_eq!(out.failures, vec![OpError::Exists { path: t.at(taken) }]);
        assert!(out.created.is_empty());
    }
    assert_eq!(t.listing(), ["a.txt", "b.txt", "c/"]);
    assert_eq!((t.read("a.txt"), t.read("b.txt")), ("alpha".to_string(), "beta".to_string()));
}

#[test]
fn renaming_to_the_same_name_does_nothing_and_a_bad_name_is_not_tried() {
    let t = Tree::new("rename-same");
    let a = t.file("a.txt", b"alpha");
    let out = go(&Request::Rename { path: a.clone(), to: "a.txt".into() });
    assert_eq!((out.untouched, out.failed, out.created.len()), (1, 0, 0));

    let out = go(&Request::Rename { path: a.clone(), to: "x/y".into() });
    assert_eq!(out.failures, vec![OpError::BadName { name: "x/y".into(), why: NameError::Separator('/') }]);
    let out = go(&Request::Rename { path: t.at("gone.txt"), to: "b.txt".into() });
    assert!(matches!(out.failures.as_slice(), [OpError::NotFound { .. }]), "{:?}", out.failures);
    assert_eq!(t.listing(), ["a.txt"]);
}

#[test]
fn a_rename_may_change_nothing_but_the_case() {
    let t = Tree::new("rename-case");
    let a = t.file("readme.txt", b"alpha");
    let out = go(&Request::Rename { path: a, to: "README.txt".into() });
    clean(&out);
    assert_eq!(t.listing(), ["README.txt"], "one entry, in the new case, on any file system");
    assert_eq!(t.read("README.txt"), "alpha");
}

/// On a file system that tells `a` from `A`, they are two files, and renaming
/// one to the other's name must be refused like any other taken name.
#[cfg(target_os = "linux")]
#[test]
fn a_change_of_case_does_not_replace_a_different_file() {
    let t = Tree::new("rename-case-two");
    let lower = t.file("a.txt", b"lower");
    t.file("A.txt", b"UPPER");
    let out = go(&Request::Rename { path: lower, to: "A.txt".into() });
    assert_eq!(out.failures, vec![OpError::Exists { path: t.at("A.txt") }]);
    assert_eq!((t.read("a.txt"), t.read("A.txt")), ("lower".to_string(), "UPPER".to_string()));
}

// ---- copy ----------------------------------------------------------------------

#[test]
fn a_copied_file_has_the_contents_and_the_date_and_the_original_stays() {
    let t = Tree::new("copy");
    let a = t.file("from/a.txt", b"alpha");
    let then = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
    fs::File::options().write(true).open(&a).expect("open").set_modified(then).expect("set time");
    let dest = t.dir("to");

    let out = copy(&[a], &dest);
    clean(&out);
    assert_eq!((out.created.clone(), out.renamed), (vec![t.at("to/a.txt")], 0));
    assert_eq!(t.listing(), ["from/", "from/a.txt", "to/", "to/a.txt"]);
    assert_eq!((t.read("from/a.txt"), t.read("to/a.txt")), ("alpha".to_string(), "alpha".to_string()));
    let copied = fs::metadata(t.at("to/a.txt")).expect("metadata").modified().expect("modified");
    assert_eq!(copied, then, "the copy says when the contents were last changed");
}

#[test]
fn a_copy_made_beside_the_original_is_called_a_copy() {
    let t = Tree::new("copy-beside");
    let a = t.file("a.txt", b"alpha");
    let d = t.dir("Photos");
    t.file("Photos/1.jpg", b"jpeg");
    for _ in 0..2 {
        let out = copy(&[a.clone(), d.clone()], &t.at(""));
        clean(&out);
        assert_eq!(out.renamed, 0, "a copy beside itself was never going to keep its name");
    }
    assert_eq!(
        t.listing(),
        [
            "Photos - Copy (2)/",
            "Photos - Copy (2)/1.jpg",
            "Photos - Copy/",
            "Photos - Copy/1.jpg",
            "Photos/",
            "Photos/1.jpg",
            "a - Copy (2).txt",
            "a - Copy.txt",
            "a.txt",
        ]
    );
}

#[test]
fn a_copy_that_meets_its_own_name_keeps_both() {
    let t = Tree::new("copy-taken");
    let a = t.file("from/a.txt", b"new");
    let d = t.dir("from/docs");
    t.file("from/docs/x", b"new x");
    t.file("to/a.txt", b"old");
    t.file("to/docs/x", b"old x");
    t.file("to/a (2).txt", b"older");

    let out = copy(&[a, d], &t.at("to"));
    clean(&out);
    assert_eq!(out.created, vec![t.at("to/a (3).txt"), t.at("to/docs (2)")]);
    assert_eq!(out.renamed, 2);
    // What was there is untouched, and the folder was not merged into.
    assert_eq!(t.read("to/a.txt"), "old");
    assert_eq!(t.read("to/a (2).txt"), "older");
    assert_eq!(t.read("to/a (3).txt"), "new");
    assert_eq!(t.read("to/docs/x"), "old x");
    assert_eq!(t.read("to/docs (2)/x"), "new x");
}

#[test]
fn a_copied_folder_has_everything_that_was_inside() {
    let t = Tree::new("copy-tree");
    let root = t.dir("from/project");
    t.file("from/project/readme.md", b"hello");
    t.file("from/project/src/main.rs", b"fn main() {}");
    t.file("from/project/src/deep/er/x.bin", &[7u8; 300_000]);
    t.dir("from/project/empty");
    let dest = t.dir("to");

    let mut reports: Vec<Progress> = Vec::new();
    let request = Request::Transfer { kind: TransferKind::Copy, sources: vec![root], dest };
    let out = run_every(&request, rename_checked, &Cancel::new(), &mut |p| reports.push(p), Duration::ZERO);
    clean(&out);

    assert_eq!(
        t.inside("to"),
        [
            "to/project/",
            "to/project/empty/",
            "to/project/readme.md",
            "to/project/src/",
            "to/project/src/deep/",
            "to/project/src/deep/er/",
            "to/project/src/deep/er/x.bin",
            "to/project/src/main.rs",
        ]
    );
    assert_eq!(fs::read(t.at("to/project/src/deep/er/x.bin")).expect("read"), vec![7u8; 300_000]);

    // Progress: what was promised at the start is what was done at the end,
    // and it never went backwards on the way.
    let (first, last) = (reports.first().expect("a first report"), reports.last().expect("a last"));
    assert_eq!((first.items_total, first.bytes_total), (8, 5 + 12 + 300_000));
    assert_eq!((first.items_done, first.bytes_done), (0, 0));
    assert_eq!((last.items_done, last.bytes_done), (last.items_total, last.bytes_total));
    assert!(reports.windows(2).all(|w| w[0].items_done <= w[1].items_done && w[0].bytes_done <= w[1].bytes_done));
    assert!(reports.len() > 8, "every step was reported: {}", reports.len());
}

#[test]
fn a_folder_cannot_be_copied_or_moved_into_itself() {
    let t = Tree::new("into-itself");
    let d = t.dir("a");
    t.file("a/x", b"x");
    let inside = t.dir("a/b/c");
    let before = t.listing();
    for dest in [d.clone(), inside] {
        let it = std::slice::from_ref(&d);
        for out in [copy(it, &dest), move_to(it, &dest), move_across(it, &dest)] {
            assert_eq!(out.failures, vec![OpError::IntoItself { path: d.clone() }]);
            assert!(out.created.is_empty());
        }
    }
    assert_eq!(t.listing(), before, "and nothing was made on the way to finding out");
}

#[test]
fn a_copy_to_somewhere_that_is_not_a_folder_fails_before_it_starts() {
    let t = Tree::new("copy-nowhere");
    let a = t.file("a.txt", b"alpha");
    let not_a_folder = t.file("b.txt", b"beta");
    let out = copy(std::slice::from_ref(&a), &not_a_folder);
    assert_eq!(out.failed, 1, "{:?}", out.failures);
    let out = copy(&[a], &t.at("missing"));
    assert!(matches!(out.failures.as_slice(), [OpError::NotFound { .. }]), "{:?}", out.failures);
    assert_eq!(t.listing(), ["a.txt", "b.txt"]);
    assert_eq!(t.read("b.txt"), "beta");
}

#[test]
fn one_item_that_is_missing_does_not_stop_the_others() {
    let t = Tree::new("copy-partial");
    let a = t.file("from/a.txt", b"alpha");
    let c = t.file("from/c.txt", b"gamma");
    let dest = t.dir("to");
    let out = copy(&[a, t.at("from/b.txt"), c], &dest);
    assert!(matches!(out.failures.as_slice(), [OpError::NotFound { .. }]), "{:?}", out.failures);
    assert_eq!(out.created, vec![t.at("to/a.txt"), t.at("to/c.txt")]);
}

#[test]
fn a_read_only_file_is_copied_and_the_copy_is_read_only() {
    let t = Tree::new("copy-readonly");
    let a = t.file("from/a.txt", b"alpha");
    let mut p = fs::metadata(&a).expect("metadata").permissions();
    p.set_readonly(true);
    fs::set_permissions(&a, p).expect("make read-only");
    let dest = t.dir("to");
    clean(&copy(&[a], &dest));
    assert_eq!(t.read("to/a.txt"), "alpha");
    assert!(fs::metadata(t.at("to/a.txt")).expect("metadata").permissions().readonly());
}

// ---- move ----------------------------------------------------------------------

#[test]
fn a_move_within_a_drive_takes_the_original_away() {
    let t = Tree::new("move");
    let a = t.file("from/a.txt", b"alpha");
    let d = t.dir("from/docs");
    t.file("from/docs/x", b"x");
    let dest = t.dir("to");
    let out = move_to(&[a, d], &dest);
    clean(&out);
    assert_eq!(out.created, vec![t.at("to/a.txt"), t.at("to/docs")]);
    assert_eq!(t.listing(), ["from/", "to/", "to/a.txt", "to/docs/", "to/docs/x"]);
    assert_eq!(t.read("to/a.txt"), "alpha");
}

#[test]
fn a_move_that_meets_its_own_name_keeps_both() {
    let t = Tree::new("move-taken");
    let a = t.file("from/a.txt", b"new");
    t.file("to/a.txt", b"old");
    let out = move_to(&[a], &t.at("to"));
    clean(&out);
    assert_eq!((out.created.clone(), out.renamed), (vec![t.at("to/a (2).txt")], 1));
    assert_eq!(t.listing(), ["from/", "to/", "to/a (2).txt", "to/a.txt"]);
    assert_eq!((t.read("to/a.txt"), t.read("to/a (2).txt")), ("old".to_string(), "new".to_string()));
}

#[test]
fn moving_something_to_the_folder_it_is_in_does_nothing() {
    let t = Tree::new("move-nowhere");
    let a = t.file("a.txt", b"alpha");
    let out = move_to(&[a], &t.at(""));
    assert_eq!((out.untouched, out.failed, out.created.len()), (1, 0, 0));
    assert_eq!(t.listing(), ["a.txt"]);
}

#[test]
fn a_move_to_another_drive_copies_and_then_removes_the_original() {
    let t = Tree::new("move-across");
    let a = t.file("from/a.txt", b"alpha");
    let d = t.dir("from/docs");
    t.file("from/docs/x", b"x");
    t.file("from/docs/deep/y", b"why");
    t.dir("from/docs/empty");
    let dest = t.dir("to");

    let mut reports: Vec<Progress> = Vec::new();
    let request = Request::Transfer { kind: TransferKind::Move, sources: vec![a, d], dest };
    let out = run_every(&request, other_drive, &Cancel::new(), &mut |p| reports.push(p), Duration::ZERO);
    clean(&out);
    assert_eq!(out.created, vec![t.at("to/a.txt"), t.at("to/docs")]);
    assert_eq!(
        t.listing(),
        ["from/", "to/", "to/a.txt", "to/docs/", "to/docs/deep/", "to/docs/deep/y", "to/docs/empty/", "to/docs/x"]
    );
    assert_eq!(t.read("to/docs/deep/y"), "why");

    // A move starts out not knowing what it will cost, and finds out.
    let (first, last) = (reports.first().expect("first"), reports.last().expect("last"));
    assert_eq!((first.items_total, first.bytes_total), (2, 0));
    assert_eq!((last.items_total, last.bytes_total), (6, 5 + 1 + 3));
    assert_eq!((last.items_done, last.bytes_done), (6, 9));
}

#[test]
fn a_move_to_another_drive_that_meets_its_own_name_keeps_both() {
    let t = Tree::new("move-across-taken");
    let a = t.file("from/a.txt", b"new");
    t.file("to/a.txt", b"old");
    let out = move_across(&[a], &t.at("to"));
    clean(&out);
    assert_eq!(t.listing(), ["from/", "to/", "to/a (2).txt", "to/a.txt"]);
    assert_eq!((t.read("to/a.txt"), t.read("to/a (2).txt")), ("old".to_string(), "new".to_string()));
}

/// The original of a moved folder goes file by file, each only if its copy is
/// there. Something in the original that has no copy stays, with the folders
/// around it, and the outcome says the original was kept.
#[test]
fn what_was_not_copied_is_not_removed() {
    let t = Tree::new("move-across-careful");
    let d = t.dir("from/docs");
    t.file("from/docs/x", b"x");
    t.file("from/docs/sub/y", b"y");
    let dest = t.dir("to");
    clean(&move_across(std::slice::from_ref(&d), &dest));
    assert_eq!(t.listing(), ["from/", "to/", "to/docs/", "to/docs/sub/", "to/docs/sub/y", "to/docs/x"]);

    // Again, the other way, with the copy tampered with before the originals
    // are due to go: one file missing from it and one a different size. That
    // is what a file written while the move was running looks like.
    let back = t.dir("back");
    let tamper: RenameFn = |from, to| {
        // The first "rename" is the move itself. Use it to prepare the lie.
        let _ = (from, to);
        Err(io::Error::from(io::ErrorKind::CrossesDevices))
    };
    let request = Request::Transfer { kind: TransferKind::Move, sources: vec![t.at("to/docs")], dest: back };
    let late = t.at("to/docs/sub/late.txt");
    let mut wrote = false;
    let out = run_every(
        &request,
        tamper,
        &Cancel::new(),
        &mut |p: Progress| {
            // Once everything has been copied and before anything is removed,
            // a file appears in the original.
            if !wrote && p.items_done == p.items_total && p.items_total > 1 {
                fs::write(&late, b"written late").expect("write late file");
                wrote = true;
            }
        },
        Duration::ZERO,
    );
    assert!(wrote, "the test never got its moment");
    assert_eq!(out.created, vec![t.at("back/docs")]);
    assert!(
        matches!(out.failures.as_slice(), [OpError::OriginalKept { path, .. }] if *path == t.at("to/docs")),
        "{:?}",
        out.failures
    );
    assert_eq!(
        t.listing(),
        [
            "back/",
            "back/docs/",
            "back/docs/sub/",
            "back/docs/sub/y",
            "back/docs/x",
            "from/",
            "to/",
            "to/docs/",
            "to/docs/sub/",
            "to/docs/sub/late.txt",
        ],
        "the late file and the folders that hold it are still there; what was copied is gone"
    );
    assert_eq!(t.read("to/docs/sub/late.txt"), "written late");
}

// ---- stopping ------------------------------------------------------------------

#[test]
fn stopping_before_the_first_item_does_nothing_at_all() {
    let t = Tree::new("cancel-early");
    let a = t.file("from/a.txt", b"alpha");
    let dest = t.dir("to");
    let cancel = Cancel::new();
    cancel.cancel();
    let request = Request::Transfer { kind: TransferKind::Copy, sources: vec![a], dest };
    let out = run(&request, rename_checked, &cancel, &mut |_| {});
    assert!(out.cancelled);
    assert!(out.created.is_empty());
    assert_eq!(t.listing(), ["from/", "from/a.txt", "to/"]);
}

#[test]
fn stopping_part_way_through_a_file_leaves_no_half_file_behind() {
    let t = Tree::new("cancel-mid");
    let a = t.file("from/a.bin", &[1u8; 1_000_000]);
    let b = t.file("from/b.bin", &[2u8; 2_000_000]);
    let dest = t.dir("to");
    let cancel = Cancel::new();
    let request = Request::Transfer { kind: TransferKind::Copy, sources: vec![a, b], dest };
    let out = run_every(
        &request,
        rename_checked,
        &cancel,
        &mut |p: Progress| {
            // The first file is done and the second has begun.
            if p.bytes_done > 1_200_000 {
                cancel.cancel();
            }
        },
        Duration::ZERO,
    );
    assert!(out.cancelled);
    assert_eq!(out.failed, 0, "being stopped is not a failure: {:?}", out.failures);
    assert_eq!(out.created, vec![t.at("to/a.bin")], "what was finished stays");
    assert_eq!(t.listing(), ["from/", "from/a.bin", "from/b.bin", "to/", "to/a.bin"]);
    assert_eq!(fs::metadata(t.at("to/a.bin")).expect("metadata").len(), 1_000_000);
}

#[test]
fn stopping_a_move_to_another_drive_keeps_every_original() {
    let t = Tree::new("cancel-move");
    let d = t.dir("from/docs");
    t.file("from/docs/a.bin", &[1u8; 600_000]);
    t.file("from/docs/b.bin", &[2u8; 600_000]);
    let dest = t.dir("to");
    let cancel = Cancel::new();
    let request = Request::Transfer { kind: TransferKind::Move, sources: vec![d], dest };
    let out = run_every(
        &request,
        other_drive,
        &cancel,
        &mut |p: Progress| {
            if p.bytes_done > 700_000 {
                cancel.cancel();
            }
        },
        Duration::ZERO,
    );
    assert!(out.cancelled);
    assert_eq!(t.inside("from"), ["from/docs/", "from/docs/a.bin", "from/docs/b.bin"]);
}

// ---- the rename this crate supplies ----------------------------------------------

#[test]
fn the_fallback_rename_refuses_to_replace() {
    let t = Tree::new("rename-checked");
    let a = t.file("a", b"alpha");
    let b = t.file("b", b"beta");
    let d = t.dir("d");
    for taken in [&b, &d] {
        let e = rename_checked(&a, taken).expect_err("the name is taken");
        assert_eq!(e.kind(), io::ErrorKind::AlreadyExists);
    }
    assert_eq!((t.read("a"), t.read("b")), ("alpha".to_string(), "beta".to_string()));
    rename_checked(&a, &t.at("c")).expect("a free name");
    assert_eq!(t.listing(), ["b", "c", "d/"]);
}

// ---- links, and what only one system has -----------------------------------------

#[cfg(unix)]
mod on_unix {
    use super::*;
    use std::os::unix::fs::{symlink, PermissionsExt};

    fn mode(path: &Path) -> u32 {
        fs::symlink_metadata(path).expect("metadata").permissions().mode() & 0o7777
    }

    /// A link inside what is copied leads to a folder outside it. The copy
    /// must hold a link, not that folder; and moving it to another drive must
    /// remove the link and leave what it points at alone.
    #[test]
    fn links_are_copied_as_links_and_never_followed() {
        let t = Tree::new("links");
        t.file("outside/secret.txt", b"not yours");
        let d = t.dir("from/docs");
        t.file("from/docs/x", b"x");
        symlink(t.at("outside"), t.at("from/docs/shortcut")).expect("link to a folder");
        symlink("x", t.at("from/docs/alias")).expect("link to a file");
        symlink("nowhere", t.at("from/docs/dangling")).expect("link to nothing");
        let top = t.at("from/top-link");
        symlink(t.at("outside"), &top).expect("a link among the items named");
        let dest = t.dir("to");

        clean(&copy(&[d.clone(), top.clone()], &dest));
        assert_eq!(
            t.inside("to"),
            ["to/docs/", "to/docs/alias@", "to/docs/dangling@", "to/docs/shortcut@", "to/docs/x", "to/top-link@"]
        );
        assert_eq!(fs::read_link(t.at("to/docs/shortcut")).expect("read link"), t.at("outside"));
        assert_eq!(fs::read_link(t.at("to/docs/alias")).expect("read link"), Path::new("x"));
        assert_eq!(fs::read_link(t.at("to/top-link")).expect("read link"), t.at("outside"));

        // Now move the originals "to another drive". The links go; what they
        // lead to stays exactly as it was.
        let away = t.dir("away");
        clean(&move_across(&[d, top], &away));
        assert_eq!(t.read("outside/secret.txt"), "not yours");
        assert!(t.inside("from").is_empty(), "{:?}", t.inside("from"));
        assert_eq!(t.inside("outside"), ["outside/secret.txt"]);
        assert_eq!(fs::read_link(t.at("away/docs/shortcut")).expect("read link"), t.at("outside"));
    }

    #[test]
    fn a_copy_is_as_private_as_its_original_and_cannot_run_as_someone_else() {
        let t = Tree::new("modes");
        let d = t.dir("from/private");
        let key = t.file("from/private/key", b"secret");
        let tool = t.file("from/private/tool", b"#!/bin/sh\n");
        fs::set_permissions(&key, fs::Permissions::from_mode(0o600)).expect("chmod");
        fs::set_permissions(&tool, fs::Permissions::from_mode(0o4755)).expect("chmod");
        fs::set_permissions(&d, fs::Permissions::from_mode(0o700)).expect("chmod");
        let dest = t.dir("to");
        clean(&copy(&[d], &dest));
        assert_eq!(mode(&t.at("to/private")), 0o700);
        assert_eq!(mode(&t.at("to/private/key")), 0o600);
        assert_eq!(mode(&t.at("to/private/tool")), 0o755, "the set-user-id bit is not passed on");
    }

    #[test]
    fn a_folder_nobody_may_write_to_is_still_copied_whole() {
        let t = Tree::new("readonly-dir");
        let d = t.dir("from/locked");
        t.file("from/locked/a", b"a");
        t.file("from/locked/sub/b", b"b");
        fs::set_permissions(t.at("from/locked/sub"), fs::Permissions::from_mode(0o555)).expect("chmod");
        fs::set_permissions(&d, fs::Permissions::from_mode(0o555)).expect("chmod");
        let dest = t.dir("to");
        let out = copy(std::slice::from_ref(&d), &dest);
        // Put it back before asserting, or the scratch folder cannot be removed.
        for p in [t.at("from/locked"), t.at("from/locked/sub"), t.at("to/locked"), t.at("to/locked/sub")] {
            let was = mode(&p);
            fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).expect("chmod back");
            if p.starts_with(t.at("to")) {
                assert_eq!(was, 0o555, "{}", p.display());
            }
        }
        clean(&out);
        assert_eq!(t.read("to/locked/sub/b"), "b");
    }

    /// A file that cannot be read fails; the rest is copied; and a move keeps
    /// all of the original, because part of it did not arrive.
    #[test]
    fn a_file_that_cannot_be_read_fails_alone_and_a_move_then_keeps_the_original() {
        let t = Tree::new("unreadable");
        let d = t.dir("from/docs");
        t.file("from/docs/a", b"a");
        let locked = t.file("from/docs/locked", b"no");
        t.file("from/docs/z", b"z");
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).expect("chmod");
        if fs::read(&locked).is_ok() {
            // Running as root: nothing is unreadable, so there is nothing to test.
            return;
        }
        let dest = t.dir("to");
        let out = copy(std::slice::from_ref(&d), &dest);
        assert_eq!(out.failures, vec![OpError::AccessDenied { path: locked.clone() }]);
        assert_eq!(out.created, vec![t.at("to/docs")]);
        assert_eq!(t.inside("to"), ["to/docs/", "to/docs/a", "to/docs/z"]);

        let away = t.dir("away");
        let out = move_across(&[d], &away);
        assert_eq!(out.failed, 1, "{:?}", out.failures);
        assert_eq!(t.inside("from"), ["from/docs/", "from/docs/a", "from/docs/locked", "from/docs/z"]);
    }

    #[test]
    fn a_name_that_is_not_text_is_copied_under_exactly_that_name() {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;
        let t = Tree::new("bytes");
        let name = OsStr::from_bytes(b"caf\xe9.txt");
        let a = t.at("from").join(name);
        fs::create_dir_all(t.at("from")).expect("mkdir");
        if fs::write(&a, b"latin-1").is_err() {
            // A file system that insists on Unicode: nothing to test here.
            return;
        }
        let dest = t.dir("to");
        clean(&copy(&[a], &dest));
        assert_eq!(fs::read(t.at("to").join(name)).expect("read by the same bytes"), b"latin-1");
    }

    // ---- names Windows would take for another --------------------------------------
    //
    // Here such names can be made, which they cannot on Windows itself, so
    // this is where what a Windows build refuses is tested: the same code,
    // held to Windows' rules.

    fn as_windows(request: &Request, rename: RenameFn) -> Outcome {
        use sift_core::ops::NameRules;
        sift_fs::ops::run_under(request, rename, &Cancel::new(), &mut |_| {}, Duration::ZERO, NameRules::Windows)
    }

    fn transfer(kind: TransferKind, sources: &[PathBuf], dest: &Path) -> Request {
        Request::Transfer { kind, sources: sources.to_vec(), dest: dest.to_path_buf() }
    }

    #[test]
    fn under_windows_rules_a_name_it_would_misread_is_left_alone() {
        let t = Tree::new("misread");
        t.file("from/report", b"the neighbour");
        let dotted = t.file("from/report.", b"the one that was asked for");
        let spaced = t.file("from/notes ", b"ends in a space");
        let device = t.file("from/NUL.txt", b"a device's name");
        let dest = t.dir("to");
        let before = t.listing();

        for source in [&dotted, &spaced, &device] {
            for kind in [TransferKind::Copy, TransferKind::Move] {
                let out = as_windows(&transfer(kind, std::slice::from_ref(source), &dest), rename_checked);
                assert_eq!(out.failures, vec![OpError::Unaddressable { path: source.clone() }], "{kind:?}");
                assert_eq!((out.failed, out.created.len(), out.untouched), (1, 0, 0));
            }
            let out = as_windows(&Request::Rename { path: source.clone(), to: "final.txt".into() }, rename_checked);
            assert_eq!(out.failures, vec![OpError::Unaddressable { path: source.clone() }]);
        }
        assert_eq!(t.listing(), before, "nothing was made, moved or renamed");
        assert_eq!(t.read("from/report"), "the neighbour");

        // The neighbour is an ordinary name and is not held back by it.
        let out = as_windows(&transfer(TransferKind::Copy, &[t.at("from/report")], &dest), rename_checked);
        clean(&out);
        assert_eq!(t.read("to/report"), "the neighbour");

        // And under this system's own rules a name is a name.
        clean(&copy(&[dotted], &dest));
        assert_eq!(t.read("to/report."), "the one that was asked for");
    }

    #[test]
    fn a_folder_holding_such_a_name_is_copied_without_it_and_is_never_moved_away_from_it() {
        let t = Tree::new("misread-inside");
        t.file("from/box/report", b"the neighbour");
        t.file("from/box/report.", b"dotted");
        t.file("from/box/inner/notes ", b"spaced");
        t.file("from/box/ok.txt", b"fine");
        let original = t.inside("from");

        let dest = t.dir("to");
        let out = as_windows(&transfer(TransferKind::Copy, &[t.at("from/box")], &dest), rename_checked);
        assert_eq!(out.created, vec![t.at("to/box")]);
        assert_eq!(out.failed, 2, "{:?}", out.failures);
        let mut refused: Vec<PathBuf> = out.failures.iter().filter_map(|e| e.path().map(Path::to_path_buf)).collect();
        refused.sort();
        assert_eq!(refused, vec![t.at("from/box/inner/notes "), t.at("from/box/report.")]);
        assert!(out.failures.iter().all(|e| matches!(e, OpError::Unaddressable { .. })));
        assert_eq!(t.inside("to"), ["to/box/", "to/box/inner/", "to/box/ok.txt", "to/box/report"]);
        assert_eq!(t.inside("from"), original);

        // A move to another drive copies what it can, and then removes
        // nothing: part of the folder did not arrive, so all of it stays.
        let away = t.dir("away");
        let out = as_windows(&transfer(TransferKind::Move, &[t.at("from/box")], &away), other_drive);
        assert_eq!(out.failed, 2, "{:?}", out.failures);
        assert_eq!(t.inside("from"), original, "the original is whole");
        assert_eq!(t.read("from/box/report."), "dotted");
        assert_eq!(t.read("from/box/report"), "the neighbour");
    }
}

#[cfg(windows)]
mod on_windows {
    use super::*;
    use std::os::windows::fs::{MetadataExt, OpenOptionsExt};

    const HIDDEN: u32 = 0x2;

    #[test]
    fn a_hidden_file_stays_hidden_when_copied() {
        let t = Tree::new("hidden");
        fs::create_dir_all(t.at("from")).expect("mkdir");
        let a = t.at("from/a.txt");
        let mut f = fs::OpenOptions::new().write(true).create_new(true).attributes(HIDDEN).open(&a).expect("create");
        io::Write::write_all(&mut f, b"alpha").expect("write");
        drop(f);
        assert_ne!(fs::metadata(&a).expect("metadata").file_attributes() & HIDDEN, 0, "the original is hidden");
        let dest = t.dir("to");
        clean(&copy(&[a], &dest));
        assert_ne!(fs::metadata(t.at("to/a.txt")).expect("metadata").file_attributes() & HIDDEN, 0);
        assert_eq!(t.read("to/a.txt"), "alpha");
    }

    /// The mark Windows keeps beside a downloaded file is a second stream of
    /// the file. A copy made by reading and writing would lose it, and with it
    /// the question Windows asks before running something from the internet.
    #[test]
    fn the_mark_of_a_downloaded_file_goes_with_its_copy() {
        let t = Tree::new("mark");
        let a = t.file("from/setup.exe", b"MZ");
        let mark = "[ZoneTransfer]\r\nZoneId=3\r\n";
        let stream = |p: &Path| PathBuf::from(format!("{}:Zone.Identifier", p.display()));
        if fs::write(stream(&a), mark).is_err() {
            // A drive without streams has no marks to keep.
            return;
        }
        let dest = t.dir("to");
        clean(&copy(std::slice::from_ref(&a), &dest));
        assert_eq!(fs::read_to_string(stream(&t.at("to/setup.exe"))).expect("the copy's mark"), mark);
        // And the date is still the original's, although the mark was written after the contents.
        let (from, to) = (fs::metadata(&a).expect("metadata"), fs::metadata(t.at("to/setup.exe")).expect("metadata"));
        assert_eq!(from.modified().expect("modified"), to.modified().expect("modified"));

        let away = t.dir("away");
        clean(&move_across(&[a], &away));
        assert_eq!(fs::read_to_string(stream(&t.at("away/setup.exe"))).expect("the moved file's mark"), mark);
    }

    /// A folder can hold `report` and `report.` side by side: another system
    /// made the second, or a program that names files the long way. Windows,
    /// handed `…\report.`, acts on `…\report`. So nothing is done to it.
    #[test]
    fn a_name_windows_would_take_for_its_neighbour_is_refused_and_the_neighbour_is_untouched() {
        let t = Tree::new("neighbour");
        let from = t.dir("from");
        let dest = t.dir("to");
        t.file("from/report", b"the neighbour");
        // The long form of the path is taken as it is written, which is the
        // only way to make such a name here.
        let exact = fs::canonicalize(&from).expect("the folder's long form");
        assert!(exact.to_string_lossy().starts_with(r"\\?\"), "{}", exact.display());
        fs::write(exact.join("report."), b"dotted").expect("a name ending in a dot, made the long way");
        let listed = || {
            let mut names: Vec<String> =
                fs::read_dir(&from).expect("list").flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
            names.sort();
            names
        };
        assert_eq!(listed(), ["report", "report."], "the folder lists both");

        // What Sift would be asked with: the folder's path and the listed name.
        let dotted = from.join("report.");
        for kind in [TransferKind::Copy, TransferKind::Move] {
            let request = Request::Transfer { kind, sources: vec![dotted.clone()], dest: dest.clone() };
            let out = go(&request);
            assert_eq!(out.failures, vec![OpError::Unaddressable { path: dotted.clone() }], "{kind:?}");
            assert!(out.created.is_empty());
        }
        let out = go(&Request::Rename { path: dotted.clone(), to: "final.txt".into() });
        assert_eq!(out.failures, vec![OpError::Unaddressable { path: dotted.clone() }]);

        assert_eq!(listed(), ["report", "report."], "both are where they were");
        assert_eq!(t.read("from/report"), "the neighbour");
        assert_eq!(fs::read(exact.join("report.")).expect("read the long way"), b"dotted");
        assert!(t.inside("to").is_empty(), "{:?}", t.inside("to"));

        // Moving the folder they are in to another drive leaves all of it.
        let away = t.dir("away");
        let out = move_across(std::slice::from_ref(&from), &away);
        assert_eq!(out.failed, 1, "{:?}", out.failures);
        assert_eq!(listed(), ["report", "report."]);
        assert_eq!(fs::read(exact.join("report.")).expect("read the long way"), b"dotted");
    }
}
