//! What a directory contains, as the rest of the application sees it.
//!
//! An [`Entry`] is the same shape whether it came from the disk scanner or from a
//! profile the engine wrote, so the view model has one input and cannot grow a
//! code path that only one source exercises.

use std::ffi::{OsStr, OsString};
use std::path::PathBuf;

/// The coarse family of an entry. The numbering matches `KINDS` in
/// `tools/native-profile.mjs`; `tests/fixtures/kinds.expect` holds both sides to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    Dir,
    File,
    Code,
    Doc,
    Rich,
    Image,
    Archive,
    Other,
}

const CODE: &[&str] = &[
    "js", "mjs", "cjs", "ts", "tsx", "jsx", "rs", "go", "py", "rb", "java", "kt", "c", "h", "cpp",
    "hpp", "cs", "php", "swift", "lua", "sh", "zsh", "sql", "css", "scss", "toml", "yaml", "yml",
    "ini", "cfg", "conf",
];
const DOC: &[&str] =
    &["md", "markdown", "txt", "rst", "org", "tex", "log", "csv", "tsv", "json", "jsonl", "ndjson"];
const RICH: &[&str] =
    &["pdf", "docx", "xlsx", "pptx", "odt", "epub", "html", "htm", "xhtml", "ipynb"];
const IMAGE: &[&str] = &["png", "jpg", "jpeg", "gif", "webp", "svg", "bmp", "ico", "avif"];
const ARCHIVE: &[&str] = &["zip", "tar", "gz", "bz2", "xz", "7z", "rar", "zst"];

impl Kind {
    /// Decode the profile's one-byte kind. Unknown values are `None`, not a guess.
    pub fn from_u8(v: u8) -> Option<Kind> {
        Some(match v {
            1 => Kind::Dir,
            2 => Kind::File,
            3 => Kind::Code,
            4 => Kind::Doc,
            5 => Kind::Rich,
            6 => Kind::Image,
            7 => Kind::Archive,
            8 => Kind::Other,
            _ => return None,
        })
    }

    /// The name the generator uses for this kind, for the cross-language fixture.
    pub fn name(self) -> &'static str {
        match self {
            Kind::Dir => "dir",
            Kind::File => "file",
            Kind::Code => "code",
            Kind::Doc => "doc",
            Kind::Rich => "rich",
            Kind::Image => "image",
            Kind::Archive => "archive",
            Kind::Other => "other",
        }
    }

    /// Short label for the Type column.
    pub fn label(self) -> &'static str {
        match self {
            Kind::Dir => "Folder",
            Kind::Code => "Code",
            Kind::Doc | Kind::Rich => "Doc",
            Kind::Image => "Image",
            Kind::Archive => "Zip",
            Kind::File | Kind::Other => "File",
        }
    }

    /// Classify a regular file by its extension, the way the engine does.
    ///
    /// The extension is what follows the last dot, provided the dot is neither the
    /// first nor the last character: `.bashrc` and `notes.` have none.
    pub fn of_file(name: &str) -> Kind {
        let Some(dot) = name.rfind('.') else {
            return Kind::File;
        };
        if dot == 0 || dot + 1 >= name.len() {
            return Kind::File;
        }
        let ext = name[dot + 1..].to_ascii_lowercase();
        let ext = ext.as_str();
        if CODE.contains(&ext) {
            Kind::Code
        } else if DOC.contains(&ext) {
            Kind::Doc
        } else if RICH.contains(&ext) {
            Kind::Rich
        } else if IMAGE.contains(&ext) {
            Kind::Image
        } else if ARCHIVE.contains(&ext) {
            Kind::Archive
        } else {
            Kind::File
        }
    }
}

/// One thing in a directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// The name as shown. Lossy when the real name is not valid Unicode.
    pub name: String,
    /// The exact name, kept only when it differs from `name`. Windows file names
    /// are arbitrary UTF-16 and POSIX ones arbitrary bytes; opening a file through
    /// its *display* name is how such a file becomes impossible to open.
    raw: Option<OsString>,
    pub kind: Kind,
    /// Bytes. `None` for a directory or when the size could not be read — which is
    /// not the same as zero, and is never shown as `0 B`.
    pub size: Option<u64>,
    /// Milliseconds since the Unix epoch. `None` means unknown, never 1970.
    pub modified_ms: Option<i64>,
    /// Dot-file on POSIX, the hidden attribute on Windows.
    pub hidden: bool,
}

impl Entry {
    /// A regular file, classified by extension.
    pub fn file(name: &str, size: Option<u64>, modified_ms: Option<i64>) -> Entry {
        Entry {
            name: name.to_string(),
            raw: None,
            kind: Kind::of_file(name),
            size,
            modified_ms,
            hidden: name.starts_with('.'),
        }
    }

    /// A directory. Directories have no size here: summing a subtree is a scan of
    /// its own, and a made-up number is worse than a dash.
    pub fn dir(name: &str, modified_ms: Option<i64>) -> Entry {
        Entry {
            name: name.to_string(),
            raw: None,
            kind: Kind::Dir,
            size: None,
            modified_ms,
            hidden: name.starts_with('.'),
        }
    }

    /// An entry with an explicit kind, for sources that already know it.
    pub fn with_kind(name: &str, kind: Kind, size: Option<u64>, modified_ms: Option<i64>) -> Entry {
        let size = if kind == Kind::Dir { None } else { size };
        Entry { name: name.to_string(), raw: None, kind, size, modified_ms, hidden: name.starts_with('.') }
    }

    /// Replace the name with one read from the operating system, keeping the
    /// exact bytes when they are not valid Unicode.
    pub fn named_by_os(mut self, os_name: OsString) -> Entry {
        match os_name.into_string() {
            Ok(s) => {
                self.name = s;
                self.raw = None;
            }
            Err(raw) => {
                self.name = raw.to_string_lossy().into_owned();
                self.raw = Some(raw);
            }
        }
        self
    }

    pub fn with_hidden(mut self, hidden: bool) -> Entry {
        self.hidden = hidden;
        self
    }

    /// The name to hand back to the operating system.
    pub fn os_name(&self) -> &OsStr {
        match &self.raw {
            Some(raw) => raw.as_os_str(),
            None => OsStr::new(&self.name),
        }
    }

    pub fn is_dir(&self) -> bool {
        self.kind == Kind::Dir
    }
}

/// The contents of one directory, unsorted.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Listing {
    pub dir: PathBuf,
    pub entries: Vec<Entry>,
    /// Entries that exist but could not be described (for example a file whose
    /// metadata is denied). They are counted rather than silently dropped, so the
    /// status bar can say the listing is incomplete.
    pub unreadable: usize,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extension_rules_match_the_engine() {
        assert_eq!(Kind::of_file("main.rs"), Kind::Code);
        assert_eq!(Kind::of_file("README.MD"), Kind::Doc, "case does not matter");
        assert_eq!(Kind::of_file("a.tar.gz"), Kind::Archive, "the last extension wins");
        assert_eq!(Kind::of_file("scan.pdf"), Kind::Rich);
        assert_eq!(Kind::of_file("icon.PNG"), Kind::Image);
        assert_eq!(Kind::of_file(".bashrc"), Kind::File, "a leading dot is not an extension");
        assert_eq!(Kind::of_file("notes."), Kind::File, "a trailing dot is not an extension");
        assert_eq!(Kind::of_file("Makefile"), Kind::File);
        assert_eq!(Kind::of_file("x.unknownext"), Kind::File);
    }

    #[test]
    fn every_kind_survives_the_byte_round_trip() {
        for v in 1u8..=8 {
            let k = Kind::from_u8(v).expect("1..=8 are defined");
            assert!(!k.name().is_empty());
            assert!(!k.label().is_empty());
        }
        assert_eq!(Kind::from_u8(0), None);
        assert_eq!(Kind::from_u8(9), None);
    }

    #[test]
    fn a_directory_never_has_a_size() {
        let d = Entry::with_kind("Projects", Kind::Dir, Some(4096), Some(1));
        assert_eq!(d.size, None, "the inode size of a directory is not its size");
        assert!(d.is_dir());
        assert!(Entry::dir(".git", None).hidden);
        assert!(!Entry::file("a.txt", Some(0), None).hidden);
    }

    #[test]
    fn the_os_name_is_the_display_name_unless_it_had_to_be_repaired() {
        let e = Entry::file("plain.txt", None, None);
        assert_eq!(e.os_name(), OsStr::new("plain.txt"));
        let e = Entry::file("x", None, None).named_by_os(OsString::from("renamed.md"));
        assert_eq!(e.name, "renamed.md");
        assert_eq!(e.os_name(), OsStr::new("renamed.md"));
    }

    #[cfg(unix)]
    #[test]
    fn a_name_that_is_not_unicode_keeps_its_exact_bytes() {
        use std::os::unix::ffi::{OsStrExt, OsStringExt};
        let raw = OsString::from_vec(vec![b'a', 0xff, b'b']);
        let e = Entry::file("placeholder", None, None).named_by_os(raw.clone());
        assert_eq!(e.name, "a\u{fffd}b", "shown with a replacement character");
        assert_eq!(e.os_name().as_bytes(), raw.as_bytes(), "opened by its real name");
    }
}
