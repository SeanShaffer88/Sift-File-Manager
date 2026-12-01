//! The command line, and the one mode that needs no window.
//!
//! Nothing in this file knows what draws the application. That is deliberate:
//! it is the part of the program that can be run and tested on a machine with no
//! display, and `--dump` is how the whole pipeline — arguments, the metadata
//! snapshot, the driver, the worker threads, the real file system — is exercised
//! from a script.

use sift_core::driver::{Backend, Driver, Wake};
use sift_core::meta::Metadata;
use sift_core::profile;
use sift_core::state::{Config, Load, Place};
use sift_fs::{StdScanner, Workers};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, RecvTimeoutError};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub const USAGE: &str = "\
usage: sift [DIR] [--profile FILE] [--dump]

  DIR             the folder to open (default: your home folder)
  --profile FILE  tags and folder colours exported by the Sift engine
                  (tools/native-profile.mjs)
  --dump          list DIR on standard output and exit, without opening a window
  --version       print the version and exit
  --help          print this and exit
  --              everything after this is a folder name, even if it begins with -";

/// How long `--dump` waits for a folder before giving up on it.
pub const DUMP_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Args {
    pub dir: Option<PathBuf>,
    pub profile: Option<PathBuf>,
    pub dump: bool,
}

/// What the command line asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Invocation {
    Run(Args),
    Help,
    Version,
}

/// Read the arguments after the program name. An error is a message for the
/// user; the caller prints it with the usage text.
pub fn parse<I, S>(args: I) -> Result<Invocation, String>
where
    I: IntoIterator<Item = S>,
    S: Into<std::ffi::OsString>,
{
    let mut out = Args::default();
    let mut options = true;
    let mut it = args.into_iter().map(Into::into);
    while let Some(arg) = it.next() {
        // A folder name need not be valid Unicode; an option always is.
        let text = arg.to_str();
        match text {
            Some("--") if options => options = false,
            Some("--help" | "-h") if options => return Ok(Invocation::Help),
            Some("--version" | "-V") if options => return Ok(Invocation::Version),
            Some("--dump") if options => out.dump = true,
            Some("--profile") if options => match it.next() {
                Some(file) if out.profile.is_none() => out.profile = Some(PathBuf::from(file)),
                Some(_) => return Err("--profile was given twice".to_string()),
                None => return Err("--profile needs a file name".to_string()),
            },
            Some(flag) if options && flag.starts_with('-') && flag.len() > 1 => {
                return Err(format!("unknown option {flag}"));
            }
            _ => {
                if arg.is_empty() {
                    return Err("an empty folder name was given".to_string());
                }
                if let Some(first) = &out.dir {
                    return Err(format!(
                        "two folders were given ({} and {}); Sift opens one",
                        first.display(),
                        Path::new(&arg).display()
                    ));
                }
                out.dir = Some(PathBuf::from(arg));
            }
        }
    }
    Ok(Invocation::Run(out))
}

/// Milliseconds since the Unix epoch. A clock set before 1970 reads as zero
/// rather than as a negative time.
pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|d| i64::try_from(d.as_millis()).ok())
        .unwrap_or(0)
}

/// Where to start: the folder that was asked for, made absolute; otherwise the
/// first sidebar place (the home folder); otherwise wherever the process is.
///
/// Making a path absolute needs the working directory, which is why it happens
/// here and not in the core. Resolving the `..` in it does not, and the core
/// does that itself for every path it is given (`sift_core::paths::tidy`) — on
/// Unix `absolute` leaves `..` alone, so `sift ../assets` arrives there as
/// `/…/native/../assets`.
pub fn start_dir(asked: Option<&Path>, places: &[Place]) -> PathBuf {
    match asked {
        // `absolute` only joins and tidies: it does not touch the disk, so a
        // folder that does not exist still gets a proper error from the listing.
        Some(dir) => std::path::absolute(dir).unwrap_or_else(|_| dir.to_path_buf()),
        None => places
            .first()
            .map(|p| p.path.clone())
            .or_else(|| std::env::current_dir().ok())
            .unwrap_or_else(|| PathBuf::from(".")),
    }
}

/// Read a metadata snapshot. The error is a sentence for the user.
pub fn load_profile(file: &Path, fold_case: bool) -> Result<Metadata, String> {
    let bytes = std::fs::read(file).map_err(|e| format!("{}: {e}", file.display()))?;
    let parsed = profile::parse(&bytes).map_err(|e| format!("{}: {e}", file.display()))?;
    Ok(parsed.metadata(fold_case))
}

/// The settings for a run, from the arguments and the machine.
pub fn config(args: &Args, places: Vec<Place>, meta: Metadata, size: (f32, f32)) -> Config {
    Config { start: start_dir(args.dir.as_deref(), &places), places, meta, now_ms: now_ms(), size }
}

/// List the start folder through the same driver and worker threads the window
/// uses, and describe the result as text. `Err` carries what to print and means
/// the folder could not be listed.
pub fn dump(cfg: Config, timeout: Duration) -> Result<String, String> {
    // The workers wake the window by calling back; here the "window" is this
    // thread, waiting on a channel.
    let (tx, rx) = channel::<()>();
    let wake: Wake = Arc::new(move || {
        // The receiver outlives every worker that matters; a late wake after
        // the dump has returned has nobody to tell, and that is fine.
        let _ = tx.send(());
    });
    // Named the way the application will name it, so that a message about it
    // and the listing of it agree.
    let dir = sift_core::paths::tidy(&cfg.start);
    let workers: Box<dyn Backend> = Box::new(Workers::new(Arc::new(StdScanner), wake));
    let mut driver = Driver::new(cfg, vec![workers]);

    let started = Instant::now();
    loop {
        driver.pump();
        match driver.app().load() {
            Load::Idle => break,
            // The error's own hint is advice for someone looking at the window
            // ("go up, or refresh"); on a command line it would be noise.
            Load::Failed { error, .. } => return Err(error.to_string()),
            Load::Loading { .. } => {}
        }
        let left = timeout.saturating_sub(started.elapsed());
        if left.is_zero() {
            return Err(format!("{}: no answer after {} s", dir.display(), timeout.as_secs()));
        }
        match rx.recv_timeout(left) {
            Ok(()) | Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => {
                return Err(format!("{}: the worker stopped without answering", dir.display()));
            }
        }
    }
    let took = started.elapsed();

    let app = driver.app();
    let model = app.model();
    let mut out = String::new();
    out.push_str(&app.snapshot());
    let _ = writeln!(out, "listed in {:.1} ms", took.as_secs_f64() * 1000.0);
    for row in (0..model.len()).filter_map(|i| model.row(i)) {
        let mut tags: Vec<&str> = row.tags.iter().map(|(leaf, _)| leaf.as_str()).collect();
        let more = row.tag_overflow();
        let overflow = format!("+{more}");
        if more > 0 {
            tags.push(&overflow);
        }
        let colour = if row.folder.is_some() { "  (coloured)" } else { "" };
        let line = format!(
            "{:<8} {:>9}  {:<12} {}{}{}{}",
            row.kind_text,
            row.size_text,
            row.age_text,
            row.name,
            if tags.is_empty() { "" } else { "  #" },
            tags.join(" #"),
            colour,
        );
        out.push_str(line.trim_end());
        out.push('\n');
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn run(args: &[&str]) -> Result<Invocation, String> {
        parse(args.iter().copied())
    }

    fn args(dir: Option<&str>, profile: Option<&str>, dump: bool) -> Invocation {
        Invocation::Run(Args { dir: dir.map(PathBuf::from), profile: profile.map(PathBuf::from), dump })
    }

    #[test]
    fn the_arguments_are_read_in_any_order() {
        assert_eq!(run(&[]), Ok(args(None, None, false)));
        assert_eq!(run(&["C:\\Users"]), Ok(args(Some("C:\\Users"), None, false)));
        assert_eq!(run(&["--dump", "/w"]), Ok(args(Some("/w"), None, true)));
        assert_eq!(run(&["/w", "--profile", "p.bin", "--dump"]), Ok(args(Some("/w"), Some("p.bin"), true)));
        assert_eq!(run(&["--profile", "p.bin"]), Ok(args(None, Some("p.bin"), false)));
        assert_eq!(run(&["--help"]), Ok(Invocation::Help));
        assert_eq!(run(&["/w", "-h"]), Ok(Invocation::Help));
        assert_eq!(run(&["--version"]), Ok(Invocation::Version));
    }

    #[test]
    fn mistakes_are_named_rather_than_guessed_at() {
        assert_eq!(run(&["--dmp"]), Err("unknown option --dmp".to_string()));
        assert_eq!(run(&["--profile"]), Err("--profile needs a file name".to_string()));
        assert_eq!(run(&["--profile", "a", "--profile", "b"]), Err("--profile was given twice".to_string()));
        assert_eq!(run(&[""]), Err("an empty folder name was given".to_string()));
        let two = run(&["/a", "/b"]).expect_err("two folders is a mistake");
        assert!(two.contains("/a") && two.contains("/b"), "{two}");
    }

    #[test]
    fn a_folder_whose_name_looks_like_an_option_can_still_be_opened() {
        assert_eq!(run(&["--", "--dump"]), Ok(args(Some("--dump"), None, false)));
        assert_eq!(run(&["--dump", "--", "-h"]), Ok(args(Some("-h"), None, true)));
        // A lone dash is a name, not an option.
        assert_eq!(run(&["-"]), Ok(args(Some("-"), None, false)));
        // The file after --profile is taken as it is, whatever it looks like.
        assert_eq!(run(&["--profile", "--dump"]), Ok(args(None, Some("--dump"), false)));
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_name_that_is_not_unicode_is_passed_through_untouched() {
        use std::ffi::OsString;
        use std::os::unix::ffi::OsStringExt;
        let raw = OsString::from_vec(vec![b'/', b't', 0xFF, 0xFE]);
        let parsed = parse([raw.clone()]).expect("bytes are a valid folder name");
        assert_eq!(parsed, Invocation::Run(Args { dir: Some(PathBuf::from(raw)), profile: None, dump: false }));
    }

    #[test]
    fn the_start_folder_is_what_was_asked_for_or_else_home() {
        let places = [
            Place { label: "Home".into(), path: PathBuf::from("/home/sean") },
            Place { label: "/".into(), path: PathBuf::from("/") },
        ];
        assert_eq!(start_dir(None, &places), PathBuf::from("/home/sean"));
        let here = std::env::current_dir().expect("a working directory");
        assert_eq!(start_dir(None, &[]), here);
        assert_eq!(start_dir(Some(Path::new("sub")), &places), here.join("sub"), "relative names are made absolute");

        // An absolute name is kept exactly, and the disk is not asked whether
        // it is there: that question belongs to the listing, which can answer
        // it with a proper error. Built from the working directory so that it
        // is absolute on whichever system this runs on.
        let ghost = here.join("no").join("such").join("place");
        assert!(!ghost.exists(), "the test needs a folder that is not there: {}", ghost.display());
        assert_eq!(start_dir(Some(&ghost), &places), ghost, "without asking whether it exists");

        // A name that starts at the root is absolute on Unix; on Windows it is
        // missing its drive, and gets the current one. Either way what comes
        // back is absolute and still ends the way it was written.
        let rooted = start_dir(Some(Path::new("/no/such/place")), &places);
        assert!(rooted.is_absolute(), "{} should be absolute", rooted.display());
        assert!(rooted.ends_with("no/such/place"), "{} should end as it was written", rooted.display());
    }

    /// A scratch directory under the system's temporary one, removed on drop.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Scratch {
            let dir = std::env::temp_dir().join(format!("sift-cli-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).expect("create the scratch directory");
            Scratch(dir)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn settings(dir: &Path) -> Config {
        let asked = Args { dir: Some(dir.to_path_buf()), profile: None, dump: true };
        config(&asked, Vec::new(), Metadata::default(), (1180.0, 720.0))
    }

    #[test]
    fn dump_lists_a_real_folder_through_the_workers() {
        let scratch = Scratch::new("dump");
        fs::write(scratch.0.join("notes.md"), b"# notes\n").expect("write");
        fs::write(scratch.0.join("big.zip"), vec![0u8; 3 * 1024 * 1024]).expect("write");
        fs::create_dir(scratch.0.join("Projects")).expect("mkdir");

        let text = dump(settings(&scratch.0), DUMP_TIMEOUT).expect("the folder lists");
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines[0], format!("dir: {}", scratch.0.display()));
        assert_eq!(lines[1], "load: idle");
        assert!(lines[2].starts_with("rows: 3 of 3 | sort: Name asc"), "{}", lines[2]);
        assert!(text.contains("summary: 1 folder \u{00B7} 2 files \u{00B7} 3.0 MB"), "{text}");
        assert!(lines.iter().any(|l| l.starts_with("listed in ")), "{text}");

        // Folders first, then names in order; each row has its kind and size.
        let rows: Vec<&str> = lines.iter().copied().skip_while(|l| !l.starts_with("listed in ")).skip(1).collect();
        assert_eq!(rows.len(), 3, "{text}");
        assert!(rows[0].starts_with("Folder") && rows[0].ends_with("Projects"), "{}", rows[0]);
        assert!(rows[1].starts_with("Zip") && rows[1].contains("3.0 MB") && rows[1].ends_with("big.zip"), "{}", rows[1]);
        assert!(rows[2].starts_with("Doc") && rows[2].contains("8 B") && rows[2].ends_with("notes.md"), "{}", rows[2]);
        assert!(!text.lines().any(|l| l.ends_with(' ')), "no trailing spaces");
    }

    #[test]
    fn dump_names_the_folder_itself_however_roundabout_the_way_it_was_asked_for() {
        let scratch = Scratch::new("roundabout");
        fs::create_dir(scratch.0.join("sub")).expect("mkdir");
        fs::write(scratch.0.join("here.txt"), b"x").expect("write");

        // The way a command line gives it: through `start_dir`, then the core.
        let asked = scratch.0.join("sub").join("..").join(".");
        let text = dump(settings(&asked), DUMP_TIMEOUT).expect("the folder lists");
        let first = text.lines().next().expect("a first line");
        assert_eq!(first, format!("dir: {}", scratch.0.display()), "its own name, with no detour left in it");
        assert!(text.lines().any(|l| l.ends_with("here.txt")), "{text}");

        // A folder that is not there is named the same way in the complaint.
        let gone = scratch.0.join("sub").join("..").join("not-here");
        let message = dump(settings(&gone), DUMP_TIMEOUT).expect_err("there is nothing to list");
        assert!(message.contains("not-here") && !message.contains(".."), "{message}");
    }

    #[test]
    fn dump_reports_a_folder_that_cannot_be_listed() {
        let scratch = Scratch::new("missing");
        let gone = scratch.0.join("not-here");
        let message = dump(settings(&gone), DUMP_TIMEOUT).expect_err("there is nothing to list");
        assert!(message.contains("not-here"), "the message names the folder: {message}");
        assert!(message.contains("does not exist"), "and says what is wrong with it: {message}");
        assert_eq!(message.lines().count(), 1, "one line, with no advice meant for the window: {message}");

        // A file is not a folder, and is reported as that rather than as missing.
        let file = scratch.0.join("plain.txt");
        fs::write(&file, b"x").expect("write");
        let message = dump(settings(&file), DUMP_TIMEOUT).expect_err("a file has no listing");
        assert!(message.contains("plain.txt") && message.to_lowercase().contains("not a folder"), "{message}");
    }

    #[test]
    fn a_profile_that_cannot_be_used_says_why() {
        let scratch = Scratch::new("profile");
        let absent = load_profile(&scratch.0.join("none.bin"), false).expect_err("no such file");
        assert!(absent.contains("none.bin"), "{absent}");

        let junk = scratch.0.join("junk.bin");
        fs::write(&junk, b"this is not a snapshot").expect("write");
        let bad = load_profile(&junk, false).expect_err("not a snapshot");
        assert!(bad.contains("junk.bin"), "{bad}");
        assert!(bad.len() > "junk.bin: ".len() + 10, "it says what is wrong, not only where: {bad}");
    }

    #[test]
    fn the_shipped_fixture_loads_as_a_profile() {
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/acme.bin");
        let meta = load_profile(&fixture, false).expect("the fixture is a valid snapshot");
        assert_ne!(meta, Metadata::default(), "and it carries tags or colours");
    }

    #[test]
    fn the_clock_reads_a_plausible_time() {
        // After 2024 and before 2100: catches a unit mix-up, not a wrong clock.
        let now = now_ms();
        assert!(now > 1_700_000_000_000 && now < 4_102_444_800_000, "{now}");
    }
}
