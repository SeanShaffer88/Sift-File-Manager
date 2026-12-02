//! "The Recycle Bin and nothing else", where Windows itself would destroy a
//! file.
//!
//! A file can fail to be recyclable through a setting a person can make in the
//! bin's properties: the bin switched off for a drive ("Don't move files to the
//! Recycle Bin. Remove files immediately when deleted."), or a bin smaller
//! than the file. In both, Explorer deletes outright, after asking. A program
//! that has switched the shell's questions off, as Sift has, is not asked.
//!
//! The first time this ran it found that the two are not alike. With the bin
//! switched off, Windows says beforehand that the file is not going to the
//! bin, and Sift's listener stops it. With a bin of 1 MB and a file of 3 MB,
//! Windows said the file was going to the bin and then destroyed it. So Sift
//! now measures what it is asked to delete against the bin before Windows
//! hears of it, and this holds both: the file that does not fit, the folder
//! that does not, the two files that fit one at a time and not together; and
//! that a file which does fit a small bin still goes to it.
//!
//! The bin's settings are the user's, in the registry, and this changes them.
//! So it runs on GitHub's build machines only, where the machine is discarded
//! afterwards, and puts back what it found all the same. Anywhere else it says
//! SKIPPED and touches nothing.
//!
//! Each deletion is made in a process of its own, which is this test program
//! run again. A process that has already used the Recycle Bin may have read
//! its settings by then, and would not be a fair witness to a change.
//!
//! It leaves a few small files, in folders named `sift-bin-settings-…`, in the
//! Recycle Bin of the machine it runs on.

#[cfg(windows)]
mod on_windows {
    use sift_platform::{Native, System};
    use std::fs;
    use std::io::Write as _;
    use std::path::{Component, Path, PathBuf, Prefix};
    use std::process::Command;

    /// Set for the process that deletes: what it is to delete, with `|` between.
    const WHAT: &str = "SIFT_BIN_SETTINGS_PATHS";

    /// Where Windows keeps each drive's Recycle Bin settings, for one user.
    const SETTINGS: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\BitBucket\Volume";
    const OFF: &str = "NukeOnDelete";
    const SIZE_MB: &str = "MaxCapacity";
    const KB: usize = 1024;

    fn on_a_build_machine() -> bool {
        std::env::var_os("CI").is_some() && std::env::var_os("GITHUB_ACTIONS").is_some()
    }

    /// Run a program that comes with Windows. Its output, if it succeeded.
    fn run(program: &str, args: &[&str]) -> Option<String> {
        let out = Command::new(program).args(args).output().ok()?;
        out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
    }

    /// `{…}`: the name Windows files a drive's settings under.
    fn volume_id(root: &str) -> Option<String> {
        let listed = run("mountvol", &[root, "/L"])?;
        let from = listed.find('{')?;
        let to = from + listed[from..].find('}')?;
        Some(listed[from..=to].to_string())
    }

    /// One number in the registry, or `None` if it is not there.
    fn read(key: &str, name: &str) -> Option<u32> {
        let text = run("reg", &["query", key, "/v", name])?;
        let value = text.split_whitespace().skip_while(|word| *word != "REG_DWORD").nth(1)?;
        u32::from_str_radix(value.trim_start_matches("0x"), 16).ok()
    }

    /// Write it, or with `None` take it away.
    fn write(key: &str, name: &str, value: Option<u32>) -> bool {
        match value {
            Some(number) => {
                run("reg", &["add", key, "/v", name, "/t", "REG_DWORD", "/d", &number.to_string(), "/f"]).is_some()
            }
            // Taking away what is not there fails, and leaves things as wanted.
            None => run("reg", &["delete", key, "/v", name, "/f"]).is_some() || read(key, name).is_none(),
        }
    }

    /// Puts the settings back as they were found, whatever happens meanwhile.
    struct PutBack {
        key: String,
        off: Option<u32>,
        size_mb: Option<u32>,
    }

    impl Drop for PutBack {
        fn drop(&mut self) {
            write(&self.key, OFF, self.off);
            write(&self.key, SIZE_MB, self.size_mb);
        }
    }

    /// Delete `paths`, all in one request, from a process that has not used
    /// the Recycle Bin before. What `trash` answered there, as text.
    fn delete_in_a_fresh_process(paths: &[PathBuf]) -> String {
        let me = std::env::current_exe().expect("this test program's own path");
        let list: Vec<String> = paths.iter().map(|path| path.display().to_string()).collect();
        let out = Command::new(me)
            .args(["on_windows::nothing_is_destroyed_when_the_bin_is_off_or_too_small", "--exact", "--nocapture"])
            .env(WHAT, list.join("|"))
            .output()
            .expect("run this test program again");
        let said = String::from_utf8_lossy(&out.stdout);
        // The test harness may print on the same line, before or after.
        match said.lines().find_map(|line| line.split_once("RESULT ").map(|(_, answer)| answer.to_string())) {
            Some(answer) => answer,
            None => format!("no answer (exit {:?}): {said} {}", out.status.code(), String::from_utf8_lossy(&out.stderr)),
        }
    }

    /// What is expected of one deletion.
    enum Expect {
        /// All of it goes to the bin.
        Recycled,
        /// None of it goes anywhere, and the answer gives this reason.
        Refused(&'static str),
        /// Either of those. Only not destroyed.
        NotDestroyed,
    }

    struct Case {
        name: &'static str,
        /// The settings for the drive: the bin switched off, and its size in
        /// megabytes. `None` takes the setting away.
        off: Option<u32>,
        size_mb: Option<u32>,
        /// The files to make, by name and size, and which names to ask for.
        files: &'static [(&'static str, usize)],
        ask: &'static [&'static str],
        expect: Expect,
    }

    /// How one case went.
    struct Seen {
        name: &'static str,
        said: String,
        /// Of what was asked for, how much is no longer where it was; and of
        /// the files that were made, how many are.
        gone: usize,
        asked: usize,
        files_left: usize,
        files: usize,
        /// The settings afterwards.
        after: (Option<u32>, Option<u32>),
    }

    #[test]
    fn nothing_is_destroyed_when_the_bin_is_off_or_too_small() {
        if let Some(list) = std::env::var_os(WHAT) {
            // This is the process that deletes. Nothing else happens in it.
            let paths: Vec<PathBuf> = list.to_string_lossy().split('|').map(PathBuf::from).collect();
            println!("RESULT {:?}", Native.trash(&paths));
            return;
        }
        if !on_a_build_machine() {
            eprintln!("SKIPPED: this changes the Recycle Bin's settings, so it runs on a build machine and nowhere else");
            return;
        }

        let dir = std::env::temp_dir().join(format!("sift-bin-settings-{}", std::process::id()));
        fs::create_dir_all(&dir).expect("a scratch folder");
        let letter = match dir.components().next() {
            Some(Component::Prefix(prefix)) => match prefix.kind() {
                Prefix::Disk(letter) | Prefix::VerbatimDisk(letter) => char::from(letter),
                other => panic!("{} is not on a drive with a letter: {other:?}", dir.display()),
            },
            _ => panic!("{} does not begin with a drive", dir.display()),
        };
        let root = format!("{letter}:\\");
        let id = volume_id(&root).unwrap_or_else(|| panic!("mountvol did not name the volume behind {root}"));
        let key = format!(r"{SETTINGS}\{id}");
        let found = (read(&key, OFF), read(&key, SIZE_MB));
        let put_back = PutBack { key: key.clone(), off: found.0, size_mb: found.1 };
        // A size everything here fits in with room to spare.
        let roomy = found.1.filter(|mb| *mb >= 64).unwrap_or(4096);

        let cases = [
            Case {
                name: "as usual",
                off: Some(0),
                size_mb: Some(roomy),
                files: &[("small.bin", 16)],
                ask: &["small.bin"],
                expect: Expect::Recycled,
            },
            // Windows says this one beforehand, and the listener stops it.
            Case {
                name: "switched off",
                off: Some(1),
                size_mb: Some(roomy),
                files: &[("small.bin", 16)],
                ask: &["small.bin"],
                expect: Expect::Refused("NoBin"),
            },
            // Windows says these are going to the bin, and destroys them. They
            // are measured first, and never reach it.
            Case {
                name: "smaller than the file",
                off: Some(0),
                size_mb: Some(1),
                files: &[("big.bin", 3 * 1024 * KB)],
                ask: &["big.bin"],
                expect: Expect::Refused("TooLarge"),
            },
            Case {
                name: "smaller than the folder",
                off: Some(0),
                size_mb: Some(1),
                files: &[("album/one.bin", 600 * KB), ("album/inner/two.bin", 600 * KB)],
                ask: &["album"],
                expect: Expect::Refused("TooLarge"),
            },
            Case {
                name: "smaller than two files together",
                off: Some(0),
                size_mb: Some(1),
                files: &[("one.bin", 600 * KB), ("two.bin", 600 * KB)],
                ask: &["one.bin", "two.bin"],
                expect: Expect::Refused("TooLarge"),
            },
            // The measuring must not refuse what a small bin does hold.
            Case {
                name: "small, and the file fits",
                off: Some(0),
                size_mb: Some(1),
                files: &[("fits.bin", 600 * KB)],
                ask: &["fits.bin"],
                expect: Expect::Recycled,
            },
            // With nothing recorded there is no size to measure against.
            // Whether Windows records one when asked is what this shows.
            Case {
                name: "not recorded",
                off: None,
                size_mb: None,
                files: &[("small.bin", 16)],
                ask: &["small.bin"],
                expect: Expect::NotDestroyed,
            },
        ];

        let mut seen = Vec::new();
        for (n, case) in cases.iter().enumerate() {
            assert!(write(&key, OFF, case.off), "could not set {OFF} under {key}");
            assert!(write(&key, SIZE_MB, case.size_mb), "could not set {SIZE_MB} under {key}");
            assert_eq!((read(&key, OFF), read(&key, SIZE_MB)), (case.off, case.size_mb), "{key}");
            let folder = dir.join(format!("case-{n}"));
            let mut made: Vec<PathBuf> = Vec::new();
            for (name, bytes) in case.files {
                let file = folder.join(name);
                fs::create_dir_all(file.parent().expect("it is in a folder")).expect("make the folder");
                fs::write(&file, vec![b'x'; *bytes]).expect("write the file");
                made.push(file);
            }
            let ask: Vec<PathBuf> = case.ask.iter().map(|name| folder.join(name)).collect();
            let said = delete_in_a_fresh_process(&ask);
            let there = |path: &Path| fs::symlink_metadata(path).is_ok();
            seen.push(Seen {
                name: case.name,
                said,
                gone: ask.iter().filter(|path| !there(path)).count(),
                asked: ask.len(),
                files_left: made.iter().filter(|path| there(path)).count(),
                files: made.len(),
                after: (read(&key, OFF), read(&key, SIZE_MB)),
            });
        }
        drop(put_back);
        assert_eq!((read(&key, OFF), read(&key, SIZE_MB)), found, "the settings were not put back under {key}");

        // For the log, whether this passes or not. Written to the stream
        // itself, because a passing test's `eprintln!` is not shown.
        let mut log = std::io::stderr();
        let _ = writeln!(log, "Recycle Bin settings under {key}, as found: {OFF} {:?}, {SIZE_MB} {:?}", found.0, found.1);
        for (case, s) in cases.iter().zip(&seen) {
            let _ = writeln!(
                log,
                "  bin {} ({OFF} {:?}, {SIZE_MB} {:?}): {} of {} asked for left their place, {} of {} files are still \
                 there; trash answered {}; settings afterwards {:?}, {:?}",
                s.name, case.off, case.size_mb, s.gone, s.asked, s.files_left, s.files, s.said, s.after.0, s.after.1
            );
        }

        for (case, s) in cases.iter().zip(&seen) {
            let name = s.name;
            let recycled = s.said.contains(&format!("recycled: {}, stopped_by: None", s.asked));
            let untouched = s.gone == 0 && s.files_left == s.files;
            match case.expect {
                Expect::Recycled => {
                    assert!(
                        recycled && s.gone == s.asked,
                        "with the bin {name}, what is asked for goes to it. It did not: {}",
                        s.said
                    );
                }
                Expect::Refused(why) => {
                    assert!(
                        !recycled,
                        "with the bin {name}, it was recycled as usual, so the setting was not in effect and this \
                         has shown nothing: {}",
                        s.said
                    );
                    assert!(untouched, "with the bin {name}, SOMETHING WAS DESTROYED. trash answered {}", s.said);
                    assert!(s.said.contains(why), "with the bin {name}, everything is still there, but trash answered {}", s.said);
                }
                Expect::NotDestroyed => {
                    assert!(
                        untouched || (recycled && s.gone == s.asked),
                        "with the bin {name}, SOMETHING WAS DESTROYED. trash answered {}",
                        s.said
                    );
                }
            }
        }
        let _ = fs::remove_dir_all(&dir);
    }
}
