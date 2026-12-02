//! Bringing a path someone wrote into the form the application keeps.
//!
//! A person can write `..` in an address, or `D:`, or a doubled separator, or
//! start the program with `../somewhere`. The operating system will happily list
//! such a path, so the mistake of keeping it as written does not show at once.
//! It shows afterwards: the address bar grows a segment called `..`, "up" from
//! `C:\Users\you\..` leads *into* `you`, and a tag recorded against
//! `C:\Users\report.txt` no longer matches the same file reached the long way
//! round, because tags are matched on the text of a path.
//!
//! So a path from outside goes through [`tidy`] before the application holds
//! it, and everything the application derives afterwards — a parent, a child,
//! a history entry — is tidy because it started tidy.
//!
//! This is arithmetic on the text of a path. Nothing here asks the disk, and
//! nothing here can: the core has no file system. That makes `..` mean "the
//! folder Up goes to", which is what Explorer and Windows itself mean by it, and
//! what a shell means by `cd ..`. It is not always what a Unix kernel means: if
//! `link` is a symbolic link, the kernel resolves `link/..` to the parent of the
//! link's *target*. The address bar gives the same answer as the Up button
//! instead, so the two can never disagree.

use std::ffi::OsStr;
use std::path::{is_separator, Component, Path, PathBuf};

/// Resolve the `.` and `..` in a path, give a bare drive its root, and leave
/// one separator between its parts.
///
/// * `a/b/..` is `a`; `a/./b` is `a/b`.
/// * Above a root there is only the root: `/..` is `/`, and `C:\..` is `C:\`.
/// * On Windows a drive with no root means the root of that drive: `D:` is
///   `D:\` and `D:work` is `D:\work`. To a console those mean "the current
///   folder on D:", a per-drive notion a window has no use for; Explorer reads
///   them the same way this does.
/// * A relative path keeps the steps up that it has nothing to cancel against:
///   `../a` stays `../a`. What `..` means there depends on where the path is
///   used, and that is not known here.
/// * `a//b` and `a/b/` are `a/b`.
///
/// A path that is already in that form comes back **exactly as it was
/// written**. On Windows that includes forward slashes: `C:/Users` means what
/// `C:\Users` means, nothing downstream tells them apart, and respelling a path
/// that was already right would be a change with no reason behind it. Only a
/// path that needed changing is rebuilt from its parts, and a rebuilt path is
/// spelled the platform's own way.
pub fn tidy(path: &Path) -> PathBuf {
    let mut kept: Vec<Component<'_>> = Vec::new();
    let mut changed = false;

    for part in path.components() {
        match part {
            Component::CurDir => changed = true,
            Component::ParentDir => match kept.last() {
                Some(Component::Normal(_)) => {
                    kept.pop();
                    changed = true;
                }
                // Above the root there is only the root.
                Some(Component::RootDir | Component::Prefix(_)) => changed = true,
                // A relative path climbing out of where it began: there is
                // nothing here to cancel the step against, so it stays.
                Some(Component::ParentDir | Component::CurDir) | None => kept.push(part),
            },
            Component::Prefix(_) | Component::RootDir | Component::Normal(_) => kept.push(part),
        }
    }

    // A prefix is only ever produced on Windows. One with no root after it is a
    // bare drive (`D:`, `D:work`) or the bare name of something that is itself
    // a root (`\\?\C:`). Either way the root is what is meant.
    let prefix_without_root = matches!(kept.first(), Some(Component::Prefix(_)))
        && !matches!(kept.get(1), Some(Component::RootDir));
    if prefix_without_root {
        kept.insert(1, Component::RootDir);
        changed = true;
    }

    // `components()` passes over a doubled separator, a `.` in the middle and a
    // separator at the end without a word, so none of those was seen above.
    // They are still in the text, and the text is what a tag is matched on.
    // Joined back together untouched, the parts spell the path with exactly one
    // separator between them; if that is not what was written, rebuild.
    let parts_joined: PathBuf = path.components().collect();
    if !same_but_for_separators(parts_joined.as_os_str(), path.as_os_str()) {
        changed = true;
    }

    if !changed {
        return path.to_path_buf();
    }
    if kept.is_empty() {
        // Everything cancelled out: `a/..`, or just `.`. An empty path names
        // nothing, so say "here" in the one way a path can.
        return PathBuf::from(".");
    }
    kept.iter().collect()
}

/// Whether two spellings differ, at most, in *which* separator stands between
/// their parts. Always plain equality on Unix, where there is only one.
fn same_but_for_separators(a: &OsStr, b: &OsStr) -> bool {
    // A separator is ASCII on every platform, and in the encoding these bytes
    // are in, an ASCII byte never occurs inside a longer character.
    fn separates(byte: u8) -> bool {
        byte.is_ascii() && is_separator(char::from(byte))
    }
    let (a, b) = (a.as_encoded_bytes(), b.as_encoded_bytes());
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x == y || (separates(*x) && separates(*y)))
}

/// The longest name a message shows whole, in characters.
pub const NAME_IN_A_MESSAGE: usize = 40;

/// A name short enough to sit in a sentence. A longer one keeps its
/// beginning and its end, which is where the extension is, with an ellipsis
/// between: a message has one line, and the part that says what went wrong
/// must not be pushed off the end of it by the name of the thing it went
/// wrong with.
pub fn short_name(name: &str) -> String {
    const TAIL: usize = 12;
    let count = name.chars().count();
    if count <= NAME_IN_A_MESSAGE {
        return name.to_string();
    }
    let head: String = name.chars().take(NAME_IN_A_MESSAGE - TAIL - 1).collect();
    let tail: String = name.chars().skip(count - TAIL).collect();
    format!("{head}\u{2026}{tail}")
}

/// The name a path ends in, as [`short_name`] gives it. A path that ends in no
/// name — a root — is given whole.
pub fn name_for_message(path: &Path) -> String {
    match path.file_name() {
        Some(name) => short_name(&name.to_string_lossy()),
        None => path.to_string_lossy().into_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::MAIN_SEPARATOR;

    /// How a rebuilt, rooted path is spelled on this platform: the root, then
    /// the names with one separator between them.
    fn rooted(names: &[&str]) -> String {
        let sep = MAIN_SEPARATOR.to_string();
        format!("{sep}{}", names.join(&sep))
    }

    fn tidied(path: &str) -> String {
        tidy(Path::new(path)).to_str().expect("these are all Unicode").to_string()
    }

    #[test]
    fn a_step_up_cancels_the_folder_before_it() {
        assert_eq!(tidied("/a/b/.."), rooted(&["a"]));
        assert_eq!(tidied("/a/b/../c"), rooted(&["a", "c"]));
        assert_eq!(tidied("/a/b/../../c"), rooted(&["c"]));
        assert_eq!(tidied("/a/b/../c/../d"), rooted(&["a", "d"]));
        assert_eq!(tidied("a/b/.."), "a");
    }

    #[test]
    fn above_the_root_there_is_only_the_root() {
        assert_eq!(tidied("/.."), rooted(&[]));
        assert_eq!(tidied("/../.."), rooted(&[]));
        assert_eq!(tidied("/a/../.."), rooted(&[]));
        assert_eq!(tidied("/../a"), rooted(&["a"]));
    }

    #[test]
    fn a_dot_means_nothing_and_is_removed() {
        assert_eq!(tidied("./a/b"), format!("a{MAIN_SEPARATOR}b"));
        assert_eq!(tidied("/a/./b"), rooted(&["a", "b"]), "also in the middle, where it is easy to miss");
        assert_eq!(tidied("/a/b/."), rooted(&["a", "b"]));
        assert_eq!(tidied("./a/.."), ".", "when everything cancels, what is left is 'here'");
        assert_eq!(tidied("."), ".");
        assert_eq!(tidied("a/.."), ".");
    }

    #[test]
    fn a_relative_path_keeps_the_steps_it_cannot_cancel() {
        let sep = MAIN_SEPARATOR;
        assert_eq!(tidied("../a"), "../a", "nothing to resolve, so it is not touched");
        assert_eq!(tidied("../.."), "../..");
        assert_eq!(tidied("a/../../b"), format!("..{sep}b"), "one step cancels, the other cannot");
        assert_eq!(tidied("a/../../../b"), format!("..{sep}..{sep}b"));
    }

    #[test]
    fn a_path_that_is_already_tidy_comes_back_as_it_was_written() {
        // Byte for byte. On Windows these are written with the "other"
        // separator, and still come back untouched.
        for written in ["/a/b", "a/b", "/", "name", "..", "../a", "/a/b.c/d e", ""] {
            assert_eq!(tidied(written), written);
        }
    }

    #[test]
    fn one_separator_is_left_between_names_and_none_at_the_end() {
        assert_eq!(tidied("/a//b"), rooted(&["a", "b"]));
        assert_eq!(tidied("/a/b/"), rooted(&["a", "b"]));
        assert_eq!(tidied("/a///b//"), rooted(&["a", "b"]));
        assert_eq!(tidied("a//b"), format!("a{MAIN_SEPARATOR}b"));
        assert_eq!(tidied("/a//b/../c/"), rooted(&["a", "c"]));
    }

    #[test]
    fn tidying_twice_changes_nothing_more() {
        let samples = [
            "/a/b/..",
            "/..",
            "/a/./b",
            "a/../../b",
            "./a",
            ".",
            "",
            "/a//b/",
            "../a",
            "a/..",
            "/a/b/../../../c",
            "/a//",
            "a/",
        ];
        for written in samples {
            let once = tidy(Path::new(written));
            let twice = tidy(&once);
            assert_eq!(twice.as_os_str(), once.as_os_str(), "{written:?} was not finished after one pass");
        }
    }

    #[test]
    fn what_comes_back_has_no_step_left_that_could_have_been_taken() {
        // The property the rest of the application relies on: after tidying, a
        // `..` can only be at the very start of a relative path, and there is
        // no `.` anywhere unless the whole path is one.
        let samples =
            ["/a/b/../c/./d/..", "/../../a", "a/b/../../..", "./../a/./..", "/a/b/c/../../../..", "/a/./b/.//c"];
        for written in samples {
            let out = tidy(Path::new(written));
            let parts: Vec<Component<'_>> = out.components().collect();
            let leading_ups = parts.iter().take_while(|c| matches!(c, Component::ParentDir)).count();
            assert!(
                parts[leading_ups..].iter().all(|c| !matches!(c, Component::ParentDir)),
                "{written:?} became {out:?}, which still has a step up after a name"
            );
            assert!(!out.has_root() || leading_ups == 0, "{written:?} became {out:?}, which steps up from a root");
            assert!(
                parts.iter().all(|c| !matches!(c, Component::CurDir)) || out == Path::new("."),
                "{written:?} became {out:?}, which still has a dot"
            );
            // And the text agrees with the parts: nothing hidden between them.
            let joined: PathBuf = out.components().collect();
            assert_eq!(joined.as_os_str(), out.as_os_str(), "{written:?} became {out:?}, which hides something");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_backslash_is_part_of_a_name_here_not_a_separator() {
        // On Unix `a\..\b` is one file name, however much it looks like a
        // Windows path. It must come through untouched: the fixture snapshots
        // carry Windows paths, and a file may really be called this.
        assert_eq!(tidied(r"a\..\b"), r"a\..\b");
        assert_eq!(tidied(r"/home/sean/C:\Users\..\x"), r"/home/sean/C:\Users\..\x");
        assert_eq!(tidied(r"/home/sean/odd\name/.."), "/home/sean");
    }

    #[cfg(unix)]
    #[test]
    fn a_name_that_is_not_unicode_survives_a_rebuild() {
        use std::os::unix::ffi::OsStrExt;
        let written = Path::new(OsStr::from_bytes(b"/data/caf\xE9/sub/.."));
        let out = tidy(written);
        assert_eq!(out.as_os_str().as_bytes(), b"/data/caf\xE9", "the bytes of the name are kept exactly");
    }

    #[test]
    fn a_long_name_keeps_both_ends_in_a_message() {
        assert_eq!(short_name("report.pdf"), "report.pdf");
        let forty = "a".repeat(36) + ".txt";
        assert_eq!(short_name(&forty), forty, "forty characters are shown whole");
        let long = "Minutes of the quarterly meeting of the committee, final version (3).docx";
        let short = short_name(long);
        assert_eq!(short, "Minutes of the quarterly me\u{2026}ion (3).docx");
        assert_eq!(short.chars().count(), NAME_IN_A_MESSAGE);
        // Counted in characters, and cut between them.
        let wide = "日".repeat(60) + ".txt";
        let short = short_name(&wide);
        assert_eq!(short.chars().count(), NAME_IN_A_MESSAGE);
        assert!(short.starts_with("日日日") && short.ends_with("日.txt"), "{short}");

        assert_eq!(name_for_message(Path::new("/w/dir/report.pdf")), "report.pdf");
        assert_eq!(name_for_message(Path::new("/")), "/", "a root has no name, and is given as it is");
        assert_eq!(name_for_message(&Path::new("/w").join(long)), short_name(long));
    }

    // What follows can only be run on Windows: only there does a path have a
    // drive, a share, or a second kind of separator.

    #[cfg(windows)]
    #[test]
    fn a_drive_with_no_root_means_the_root_of_that_drive() {
        assert_eq!(tidied("D:"), r"D:\");
        assert_eq!(tidied("D:work"), r"D:\work");
        assert_eq!(tidied(r"D:work\notes\.."), r"D:\work");
        assert_eq!(tidied("D:.."), r"D:\", "and there is nothing above it");
        assert_eq!(tidied(r"D:..\work"), r"D:\work");
    }

    #[cfg(windows)]
    #[test]
    fn a_drive_root_is_as_far_up_as_it_goes() {
        assert_eq!(tidied(r"C:\.."), r"C:\");
        assert_eq!(tidied(r"C:\Users\..\.."), r"C:\");
        assert_eq!(tidied(r"C:\Users\sean\.."), r"C:\Users");
        assert_eq!(tidied(r"C:\Users\sean\..\bob\."), r"C:\Users\bob");
    }

    #[cfg(windows)]
    #[test]
    fn either_slash_separates_and_a_rebuilt_path_uses_backslashes() {
        assert_eq!(tidied("C:/Users/sean/../bob"), r"C:\Users\bob");
        assert_eq!(tidied(r"C:\Users/sean\..\bob/"), r"C:\Users\bob");
        assert_eq!(tidied(r"C:\Users\\sean"), r"C:\Users\sean");
        assert_eq!(tidied(r"C:\Users\sean\"), r"C:\Users\sean", "a separator at the end goes");
        // With nothing to change the path is not rebuilt, so it keeps the
        // slashes it was written with.
        assert_eq!(tidied("C:/Users/sean"), "C:/Users/sean");
        assert_eq!(tidied(r"C:\Users\sean"), r"C:\Users\sean");
        assert_eq!(tidied(r"C:\"), r"C:\", "a root keeps the separator that makes it one");
        assert_eq!(tidied("C:/"), "C:/");
    }

    #[cfg(windows)]
    #[test]
    fn a_share_is_a_root_of_its_own() {
        assert_eq!(tidied(r"\\server\share\.."), r"\\server\share\");
        assert_eq!(tidied(r"\\server\share\a\..\b"), r"\\server\share\b");
        assert_eq!(tidied(r"\\server\share\a\..\.."), r"\\server\share\");
        assert_eq!(tidied(r"\\server\share\a"), r"\\server\share\a");
        assert_eq!(tidied(r"\\server\share\"), r"\\server\share\");
    }

    #[cfg(windows)]
    #[test]
    fn a_rooted_path_with_no_drive_is_resolved_without_inventing_one() {
        // The application joins such a path onto the current folder first, which
        // gives it the current drive. Alone, it stays as rooted as it was.
        assert_eq!(tidied(r"\Users\.."), r"\");
        assert_eq!(tidied(r"\Users\sean\..\bob"), r"\Users\bob");
    }
}
