//! Where each thing goes.

use crate::payload::{PROGRAM, UNINSTALLER};
use std::path::{Path, PathBuf};

/// The folder's name, under the user's programs folder.
pub const FOLDER: &str = "Sift";
/// The shortcut's file name, in the Start menu's programs folder.
pub const SHORTCUT: &str = "Sift.lnk";

/// The places a setup writes to and removes from, for one user.
///
/// There is no way to ask for a different folder. A setup that accepts any
/// folder is also an uninstaller that deletes from any folder; with one fixed
/// place, neither half can be pointed somewhere it should not be.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Layout {
    /// The folder the program lives in.
    pub dir: PathBuf,
    /// The Start menu shortcut.
    pub shortcut: PathBuf,
    /// Folders a running uninstaller may move itself to, in order of
    /// preference: Windows lets a running program be moved but not deleted, so
    /// this is how the program's folder can be emptied by something inside it.
    pub scratch: Vec<PathBuf>,
}

impl Layout {
    /// The layout for a user whose programs live under `programs`
    /// (`%LOCALAPPDATA%\Programs`) and whose Start menu shortcuts live in
    /// `start_menu` (`…\Start Menu\Programs`).
    pub fn for_user(programs: &Path, start_menu: &Path, scratch: Vec<PathBuf>) -> Layout {
        Layout { dir: programs.join(FOLDER), shortcut: start_menu.join(SHORTCUT), scratch }
    }

    /// A file in the program's folder.
    pub fn file(&self, name: &str) -> PathBuf {
        self.dir.join(name)
    }

    /// The program.
    pub fn program(&self) -> PathBuf {
        self.file(PROGRAM)
    }

    /// The copy of the setup program that removes it.
    pub fn uninstaller(&self) -> PathBuf {
        self.file(UNINSTALLER)
    }
}

/// The name a file is written under before it takes its real one.
///
/// A file is written whole beside its destination and then renamed over it, so
/// a write that is cut short leaves this name behind and the real file as it
/// was — never a program that is half of one version.
pub fn staged(path: &Path) -> PathBuf {
    let mut name = path.file_name().map(|n| n.to_os_string()).unwrap_or_default();
    name.push(".new");
    path.with_file_name(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everything_hangs_off_the_two_folders_it_was_given() {
        let l = Layout::for_user(Path::new("/p"), Path::new("/s"), vec![PathBuf::from("/t")]);
        assert_eq!(l.dir, Path::new("/p/Sift"));
        assert_eq!(l.program(), Path::new("/p/Sift/sift.exe"));
        assert_eq!(l.uninstaller(), Path::new("/p/Sift/uninstall.exe"));
        assert_eq!(l.shortcut, Path::new("/s/Sift.lnk"));
        // The folder is one of Sift's own, never the programs folder itself:
        // removal empties and removes `dir`.
        assert_ne!(l.dir, Path::new("/p"));
        assert_eq!(l.dir.parent(), Some(Path::new("/p")));
    }

    #[test]
    fn a_staged_file_sits_beside_its_destination() {
        assert_eq!(staged(Path::new("/p/Sift/sift.exe")), Path::new("/p/Sift/sift.exe.new"));
        assert_eq!(staged(Path::new("LICENSE.txt")), Path::new("LICENSE.txt.new"));
    }
}
