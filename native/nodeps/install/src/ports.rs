//! The outside world, as three traits.
//!
//! Everything a setup does to a machine goes through one of these, so every
//! decision about *what* to do can be tested with a scratch folder and two
//! stand-ins, and the code that talks to Windows has nothing left to decide.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

/// The file system, cut down to what a setup needs.
///
/// There is deliberately no "remove this folder and everything in it". A folder
/// goes only when it is empty, so a mistake about which folder it is cannot
/// cost anyone their files.
pub trait Files {
    /// Whether anything is at `path`.
    fn exists(&self, path: &Path) -> bool;
    /// Create `dir` and any missing parents.
    fn create_dir_all(&self, dir: &Path) -> io::Result<()>;
    /// The whole of a file.
    fn read(&self, path: &Path) -> io::Result<Vec<u8>>;
    /// Create or overwrite a file, and wait until it is on the disk.
    fn write(&self, path: &Path, bytes: &[u8]) -> io::Result<()>;
    /// Give a file a new name, replacing whatever has that name.
    fn rename(&self, from: &Path, to: &Path) -> io::Result<()>;
    /// Delete one file.
    fn remove_file(&self, path: &Path) -> io::Result<()>;
    /// Delete one folder, which must be empty.
    fn remove_dir(&self, dir: &Path) -> io::Result<()>;
}

/// The real file system.
#[derive(Debug, Clone, Copy, Default)]
pub struct Disk;

impl Files for Disk {
    fn exists(&self, path: &Path) -> bool {
        // A link that points nowhere still occupies the name.
        fs::symlink_metadata(path).is_ok()
    }

    fn create_dir_all(&self, dir: &Path) -> io::Result<()> {
        fs::create_dir_all(dir)
    }

    fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
        fs::read(path)
    }

    fn write(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        // Written through a fresh handle rather than copied from another file:
        // copying a downloaded program carries its "this came from the
        // internet" mark along, and Windows would then question the user about
        // a file this setup put there itself.
        let mut file = fs::File::create(path)?;
        file.write_all(bytes)?;
        file.sync_all()
    }

    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        fs::rename(from, to)
    }

    fn remove_file(&self, path: &Path) -> io::Result<()> {
        fs::remove_file(path)
    }

    fn remove_dir(&self, dir: &Path) -> io::Result<()> {
        fs::remove_dir(dir)
    }
}

/// One value under a registry key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Value {
    Text(String),
    Number(u32),
}

/// A Start menu shortcut to create.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shortcut {
    /// The shortcut file itself.
    pub link: PathBuf,
    /// What it starts.
    pub target: PathBuf,
    /// The folder the program starts in.
    pub start_in: PathBuf,
    /// The line shown when the pointer rests on it.
    pub description: String,
}

/// The parts of the machine that are not files: the list of installed apps and
/// the Start menu. On Windows these are the registry and the shell.
pub trait Host {
    /// Set values under a key of the current user's registry, creating the key
    /// if it is not there.
    fn set_values(&mut self, key: &str, values: &[(&str, Value)]) -> io::Result<()>;
    /// A text value, or `None` if the key or the value is not there.
    fn text(&self, key: &str, name: &str) -> io::Result<Option<String>>;
    /// Delete a key that has no subkeys. Returns whether it was there.
    fn delete_key(&mut self, key: &str) -> io::Result<bool>;
    /// Create a shortcut, replacing one of the same name.
    fn create_shortcut(&mut self, shortcut: &Shortcut) -> io::Result<()>;
}

/// How a message should feel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    /// A question, or a plain fact.
    Plain,
    /// It worked.
    Good,
    /// Something needs doing first.
    Warning,
    /// It did not work.
    Bad,
}

/// A question with a way out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Prompt {
    pub heading: String,
    pub body: String,
    /// The label of the button that says yes.
    pub accept: &'static str,
    pub tone: Tone,
}

/// Something to read and dismiss.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    pub heading: String,
    pub body: String,
    pub tone: Tone,
    /// One further thing the person may choose to do from here.
    pub offer: Option<&'static str>,
}

/// The person at the machine, or the absence of one.
pub trait Ui {
    /// Ask before doing anything. `true` means go ahead.
    fn confirm(&mut self, prompt: &Prompt) -> bool;
    /// Ask whether to try again after something the person can put right.
    /// `true` means they say they have.
    fn retry(&mut self, prompt: &Prompt) -> bool;
    /// Say how it went. `true` means the offer was taken up.
    fn notify(&mut self, notice: &Notice) -> bool;
}

/// Nobody to ask: `--quiet`.
///
/// Every question is answered the way the command line already did — go ahead —
/// except the one that needs a person to do something, which is answered no.
/// What a dialog would have said is written out instead: good news to the
/// first stream, bad news to the second.
pub struct Quiet<'a> {
    pub out: &'a mut dyn Write,
    pub err: &'a mut dyn Write,
}

impl Quiet<'_> {
    fn say(&mut self, tone: Tone, heading: &str, body: &str) {
        let stream: &mut dyn Write = match tone {
            Tone::Plain | Tone::Good => &mut *self.out,
            Tone::Warning | Tone::Bad => &mut *self.err,
        };
        // A closed stream is not a reason to fail an install that worked.
        let _ = writeln!(stream, "{heading}");
        for line in body.lines().filter(|line| !line.trim().is_empty()) {
            let _ = writeln!(stream, "  {line}");
        }
        let _ = stream.flush();
    }
}

impl Ui for Quiet<'_> {
    fn confirm(&mut self, _prompt: &Prompt) -> bool {
        true
    }

    fn retry(&mut self, prompt: &Prompt) -> bool {
        self.say(Tone::Bad, &prompt.heading, &prompt.body);
        false
    }

    fn notify(&mut self, notice: &Notice) -> bool {
        self.say(notice.tone, &notice.heading, &notice.body);
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn with_nobody_to_ask_good_news_and_bad_news_go_to_different_streams() {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let mut ui = Quiet { out: &mut out, err: &mut err };
        let question = Prompt { heading: "Install?".into(), body: "x".into(), accept: "Install", tone: Tone::Plain };
        assert!(ui.confirm(&question), "the command line was the consent");
        assert!(!ui.notify(&Notice {
            heading: "Done.".into(),
            body: "first\n\nsecond".into(),
            tone: Tone::Good,
            offer: Some("Open"),
        }));
        assert!(!ui.retry(&Prompt {
            heading: "Sift is running.".into(),
            body: "Close it.".into(),
            accept: "Try again",
            tone: Tone::Warning,
        }));
        assert!(!ui.notify(&Notice { heading: "Failed.".into(), body: String::new(), tone: Tone::Bad, offer: None }));
        // The question itself is not printed: nobody was asked.
        assert_eq!(String::from_utf8(out).unwrap(), "Done.\n  first\n  second\n");
        assert_eq!(String::from_utf8(err).unwrap(), "Sift is running.\n  Close it.\nFailed.\n");
    }
}
