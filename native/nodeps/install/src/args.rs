//! The setup program's command line.

use std::ffi::OsStr;

/// What to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Install,
    Uninstall,
}

/// A run of the setup program.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Options {
    pub mode: Mode,
    /// Ask nothing and show nothing; the exit code is the answer.
    pub quiet: bool,
    /// Say what would be done, and do none of it.
    pub dry_run: bool,
}

/// What the command line asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Invocation {
    Run(Options),
    Help,
    Version,
}

/// The file name the installed copy of the setup program has, without its
/// extension. A program with this name removes Sift unless told otherwise:
/// someone who double-clicks `uninstall.exe` means what it says.
const UNINSTALLER_STEM: &str = "uninstall";

/// Read the arguments after the program name.
///
/// `program` is the running file's name without its extension. An error is a
/// message for the user; the caller prints it with the usage text.
pub fn parse<I, S>(args: I, program: Option<&OsStr>) -> Result<Invocation, String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    let named_uninstall =
        program.and_then(OsStr::to_str).is_some_and(|stem| stem.eq_ignore_ascii_case(UNINSTALLER_STEM));
    let mut options = Options {
        mode: if named_uninstall { Mode::Uninstall } else { Mode::Install },
        quiet: false,
        dry_run: false,
    };
    for arg in args {
        let arg = arg.as_ref();
        match arg.to_str() {
            Some("--help" | "-h" | "/?") => return Ok(Invocation::Help),
            Some("--version" | "-V") => return Ok(Invocation::Version),
            Some("--quiet") => options.quiet = true,
            Some("--uninstall") => options.mode = Mode::Uninstall,
            Some("--dry-run") => options.dry_run = true,
            // There is nothing to name: not a folder to install into, and not a
            // file to install. Anything else is a mistake worth stopping for,
            // because the alternative is to install when asked for something
            // this program did not understand.
            _ => return Err(format!("{} was not understood", arg.to_string_lossy())),
        }
    }
    Ok(Invocation::Run(options))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(args: &[&str], program: &str) -> Result<Invocation, String> {
        parse(args.iter().copied(), Some(OsStr::new(program)))
    }

    fn options(mode: Mode, quiet: bool, dry_run: bool) -> Result<Invocation, String> {
        Ok(Invocation::Run(Options { mode, quiet, dry_run }))
    }

    #[test]
    fn with_no_arguments_it_installs_and_asks_first() {
        assert_eq!(run(&[], "Sift-Setup-1.2.0-x64"), options(Mode::Install, false, false));
        assert_eq!(parse(Vec::<&str>::new(), None), options(Mode::Install, false, false));
    }

    #[test]
    fn each_option_does_one_thing_and_they_combine() {
        assert_eq!(run(&["--quiet"], "setup"), options(Mode::Install, true, false));
        assert_eq!(run(&["--uninstall"], "setup"), options(Mode::Uninstall, false, false));
        assert_eq!(run(&["--dry-run"], "setup"), options(Mode::Install, false, true));
        assert_eq!(run(&["--uninstall", "--quiet"], "setup"), options(Mode::Uninstall, true, false));
        assert_eq!(run(&["--quiet", "--uninstall", "--dry-run"], "setup"), options(Mode::Uninstall, true, true));
        // Saying it twice is not a contradiction.
        assert_eq!(run(&["--quiet", "--quiet"], "setup"), options(Mode::Install, true, false));
    }

    #[test]
    fn the_copy_named_uninstall_removes_without_being_told() {
        assert_eq!(run(&[], "uninstall"), options(Mode::Uninstall, false, false));
        assert_eq!(run(&[], "UNINSTALL"), options(Mode::Uninstall, false, false));
        assert_eq!(run(&["--quiet"], "Uninstall"), options(Mode::Uninstall, true, false));
        // Windows runs it with the option as well; the two agree.
        assert_eq!(run(&["--uninstall", "--quiet"], "uninstall"), options(Mode::Uninstall, true, false));
        // Only that exact name.
        assert_eq!(run(&[], "uninstaller"), options(Mode::Install, false, false));
        assert_eq!(run(&[], "sift-uninstall"), options(Mode::Install, false, false));
    }

    #[test]
    fn help_and_version_win_over_everything_before_them() {
        assert_eq!(run(&["--help"], "setup"), Ok(Invocation::Help));
        assert_eq!(run(&["-h"], "setup"), Ok(Invocation::Help));
        assert_eq!(run(&["/?"], "setup"), Ok(Invocation::Help));
        assert_eq!(run(&["--quiet", "--version"], "setup"), Ok(Invocation::Version));
        assert_eq!(run(&["-V"], "uninstall"), Ok(Invocation::Version));
    }

    #[test]
    fn anything_else_is_refused_rather_than_guessed_at() {
        for bad in ["--silent", "/S", "/quiet", "--dir", "C:\\Somewhere", "--QUIET", "-q", "", "--uninstall=yes"] {
            let err = run(&[bad], "setup").expect_err(bad);
            assert!(err.contains("was not understood"), "{bad:?}: {err}");
        }
        // And it is refused even after options that were understood: a typo
        // must not turn "remove quietly" into "remove, and ask".
        assert!(run(&["--uninstall", "--quite"], "setup").is_err());
    }

    #[cfg(unix)]
    #[test]
    fn an_argument_that_is_not_text_is_refused_too() {
        use std::os::unix::ffi::OsStrExt;
        let odd = OsStr::from_bytes(&[0x2d, 0x2d, 0xff]);
        assert!(parse([odd], None).is_err());
    }
}
