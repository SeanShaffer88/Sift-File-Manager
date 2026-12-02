//! The files a setup program carries.
//!
//! The list of names is closed. A setup can only install files named here, and
//! removal works from the same list, so what is on disk under Sift's folder is
//! always something this code knows by name — which is what lets removal avoid
//! ever deleting a folder's contents wholesale.

/// The program.
pub const PROGRAM: &str = "sift.exe";
/// The setup program itself, kept beside the program so it can be removed.
/// Never carried: it is the thing doing the carrying.
pub const UNINSTALLER: &str = "uninstall.exe";
/// Sift's own licence.
pub const LICENCE: &str = "LICENSE.txt";
/// The licences of the code Sift is built with.
pub const NOTICES: &str = "THIRD-PARTY-NOTICES.txt";

/// Every name a setup may carry, in the order they are written. The program is
/// first because it is the one file that can be in use.
pub const CARRIED: [&str; 3] = [PROGRAM, LICENCE, NOTICES];

/// Names an earlier version installed and this one does not. They are still
/// removed, on update and on removal. A file that stops being carried moves
/// from the list above to this one; it is never just dropped, or the last copy
/// of it would be left on every machine that had it.
pub const RETIRED: [&str; 0] = [];

/// One carried file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Item<'a> {
    pub name: &'a str,
    pub bytes: &'a [u8],
}

/// What a setup program installs: the program, and whichever of the other
/// carried files it was built with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Payload<'a> {
    items: Vec<Item<'a>>,
}

/// Why a set of files is not something to install.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PayloadError {
    /// The program itself is not among them.
    NoProgram,
    /// A name that is not on the list.
    Unknown(String),
    /// The same name twice.
    Twice(String),
    /// A file with nothing in it — which is what a build that could not find
    /// its input tends to produce.
    Empty(String),
}

impl std::fmt::Display for PayloadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PayloadError::NoProgram => write!(f, "{PROGRAM} is not among the files"),
            PayloadError::Unknown(name) => write!(f, "{name} is not a file Sift's setup installs"),
            PayloadError::Twice(name) => write!(f, "{name} was given twice"),
            PayloadError::Empty(name) => write!(f, "{name} is empty"),
        }
    }
}

impl<'a> Payload<'a> {
    /// Check a set of named files and put them in the order they are written.
    pub fn new(files: &[(&'a str, &'a [u8])]) -> Result<Payload<'a>, PayloadError> {
        let mut items: Vec<Item<'a>> = Vec::with_capacity(files.len());
        for &(name, bytes) in files {
            if !CARRIED.contains(&name) {
                return Err(PayloadError::Unknown(name.to_string()));
            }
            if items.iter().any(|item| item.name == name) {
                return Err(PayloadError::Twice(name.to_string()));
            }
            if bytes.is_empty() {
                return Err(PayloadError::Empty(name.to_string()));
            }
            items.push(Item { name, bytes });
        }
        if !items.iter().any(|item| item.name == PROGRAM) {
            return Err(PayloadError::NoProgram);
        }
        items.sort_by_key(|item| CARRIED.iter().position(|name| *name == item.name));
        Ok(Payload { items })
    }

    /// The files, program first.
    pub fn items(&self) -> &[Item<'a>] {
        &self.items
    }

    /// Their size together, in bytes.
    pub fn size(&self) -> u64 {
        self.items.iter().map(|item| item.bytes.len() as u64).sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_program_is_required_and_comes_first() {
        let p = Payload::new(&[(NOTICES, b"n"), (LICENCE, b"l"), (PROGRAM, b"MZ")]).unwrap();
        let names: Vec<&str> = p.items().iter().map(|i| i.name).collect();
        assert_eq!(names, [PROGRAM, LICENCE, NOTICES]);
        assert_eq!(p.size(), 4);

        assert_eq!(Payload::new(&[]), Err(PayloadError::NoProgram));
        assert_eq!(Payload::new(&[(LICENCE, b"l")]), Err(PayloadError::NoProgram));
        // The program alone is a complete payload.
        assert_eq!(Payload::new(&[(PROGRAM, b"MZ")]).unwrap().items().len(), 1);
    }

    #[test]
    fn a_name_that_is_not_on_the_list_is_refused() {
        for name in ["readme.txt", "..\\sift.exe", "sub/sift.exe", "C:\\Windows\\notepad.exe", "", ".", "SIFT.EXE"] {
            assert_eq!(
                Payload::new(&[(PROGRAM, b"MZ"), (name, b"x")]),
                Err(PayloadError::Unknown(name.to_string())),
                "{name:?}"
            );
        }
        // The uninstaller is written from the running program, never carried:
        // a setup that carried one could be made to install something else as
        // the thing Windows runs to remove Sift.
        assert_eq!(
            Payload::new(&[(PROGRAM, b"MZ"), (UNINSTALLER, b"MZ")]),
            Err(PayloadError::Unknown(UNINSTALLER.to_string()))
        );
    }

    #[test]
    fn a_repeated_or_empty_file_is_refused() {
        assert_eq!(
            Payload::new(&[(PROGRAM, b"MZ"), (PROGRAM, b"MZ")]),
            Err(PayloadError::Twice(PROGRAM.to_string()))
        );
        assert_eq!(Payload::new(&[(PROGRAM, b"")]), Err(PayloadError::Empty(PROGRAM.to_string())));
        assert_eq!(
            Payload::new(&[(PROGRAM, b"MZ"), (LICENCE, b"")]),
            Err(PayloadError::Empty(LICENCE.to_string()))
        );
    }

    #[test]
    fn every_name_is_a_plain_file_name() {
        // Each is joined to the install folder as it stands. One with a
        // separator or a `..` in it would name a file somewhere else.
        for name in CARRIED.iter().chain(RETIRED.iter()).chain(std::iter::once(&UNINSTALLER)) {
            assert!(!name.is_empty());
            assert!(!name.contains(['/', '\\', ':']), "{name}");
            assert!(*name != "." && *name != "..", "{name}");
            assert_eq!(std::path::Path::new(name).file_name().and_then(|n| n.to_str()), Some(*name));
        }
        assert!(!CARRIED.contains(&UNINSTALLER));
        assert_eq!(CARRIED[0], PROGRAM);
        // A name is on one list or the other, never both.
        for name in RETIRED {
            assert!(!CARRIED.contains(&name), "{name}");
        }
    }
}
