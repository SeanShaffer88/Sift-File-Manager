//! "The Recycle Bin and nothing else", in the two places where Windows itself
//! would destroy a file.
//!
//! Sift's delete rests on one thing Windows says: before each item, whether it
//! is going to the Recycle Bin. `win32.rs` tests that with a file on a network
//! place, which has no bin. There are two more ways for a file not to be
//! recyclable, and both are settings a person can make in the bin's
//! properties: the bin switched off for a drive ("Don't move files to the
//! Recycle Bin. Remove files immediately when deleted."), and a bin smaller
//! than the file. In both, Explorer deletes outright, after asking. A program
//! that has switched the shell's questions off, as Sift has, is not asked. What
//! happens to the file then is what this is here to find out, and to hold.
//!
//! Those settings are the user's, in the registry, and this changes them. So
//! it runs on GitHub's build machines only, where the machine is discarded
//! afterwards, and puts back what it found all the same. Anywhere else it
//! says SKIPPED and touches nothing.
//!
//! Each deletion is made in a process of its own, which is this test program
//! run again. A process that has already used the Recycle Bin may have read
//! its settings by then, and would not be a fair witness to a change.
//!
//! It leaves a small file or two, named `sift-bin-settings-…`, in the Recycle
//! Bin of the machine it runs on.

#[cfg(windows)]
mod on_windows {
    use sift_platform::{Native, System};
    use std::fs;
    use std::io::Write as _;
    use std::path::{Component, Path, PathBuf, Prefix};
    use std::process::Command;

    /// Set for the process that deletes: the file it is to delete.
    const FILE: &str = "SIFT_BIN_SETTINGS_FILE";

    /// Where Windows keeps each drive's Recycle Bin settings, for one user.
    const SETTINGS: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\BitBucket\Volume";
    const OFF: &str = "NukeOnDelete";
    const SIZE_MB: &str = "MaxCapacity";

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

    /// Delete `file` from a process that has not used the Recycle Bin before,
    /// and return what `trash` answered there, as text.
    fn delete_in_a_fresh_process(file: &Path) -> String {
        let me = std::env::current_exe().expect("this test program's own path");
        let out = Command::new(me)
            .args(["on_windows::nothing_is_destroyed_when_the_bin_is_off_or_too_small", "--exact", "--nocapture"])
            .env(FILE, file)
            .output()
            .expect("run this test program again");
        let said = String::from_utf8_lossy(&out.stdout);
        // The test harness may print on the same line, before or after.
        match said.lines().find_map(|line| line.split_once("RESULT ").map(|(_, answer)| answer.to_string())) {
            Some(answer) => answer,
            None => format!("no answer (exit {:?}): {said} {}", out.status.code(), String::from_utf8_lossy(&out.stderr)),
        }
    }

    struct Case {
        name: &'static str,
        off: u32,
        size_mb: u32,
        bytes: usize,
    }

    #[test]
    fn nothing_is_destroyed_when_the_bin_is_off_or_too_small() {
        if let Some(file) = std::env::var_os(FILE) {
            // This is the process that deletes. Nothing else happens in it.
            let file = PathBuf::from(file);
            println!("RESULT {:?}", Native.trash(std::slice::from_ref(&file)));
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
        // A size the first two cases fit in with room to spare.
        let roomy = found.1.filter(|mb| *mb >= 64).unwrap_or(4096);

        let cases = [
            Case { name: "as usual", off: 0, size_mb: roomy, bytes: 16 },
            Case { name: "switched off", off: 1, size_mb: roomy, bytes: 16 },
            Case { name: "too small", off: 0, size_mb: 1, bytes: 3 * 1024 * 1024 },
        ];
        let mut seen = Vec::new();
        for case in &cases {
            assert!(write(&key, OFF, Some(case.off)), "could not set {OFF} under {key}");
            assert!(write(&key, SIZE_MB, Some(case.size_mb)), "could not set {SIZE_MB} under {key}");
            assert_eq!((read(&key, OFF), read(&key, SIZE_MB)), (Some(case.off), Some(case.size_mb)), "{key}");
            let file = dir.join(format!("{}.bin", case.name.replace(' ', "-")));
            fs::write(&file, vec![b'x'; case.bytes]).expect("write the file");
            let said = delete_in_a_fresh_process(&file);
            seen.push((case.name, said, file.is_file()));
        }
        drop(put_back);
        assert_eq!((read(&key, OFF), read(&key, SIZE_MB)), found, "the settings were not put back under {key}");

        // For the log, whether this passes or not. Written to the stream
        // itself, because a passing test's `eprintln!` is not shown.
        let mut log = std::io::stderr();
        let _ = writeln!(log, "Recycle Bin settings under {key}, as found: {OFF} {:?}, {SIZE_MB} {:?}", found.0, found.1);
        for (name, said, still_there) in &seen {
            let where_now = if *still_there { "is still there" } else { "is gone from its folder" };
            let _ = writeln!(log, "  bin {name}: the file {where_now}; trash answered {said}");
        }

        let (name, said, still_there) = &seen[0];
        assert!(
            said.contains("recycled: 1") && !*still_there,
            "with the bin {name}, a file goes to it. It did not, so nothing below means anything: {said}"
        );
        for (name, said, still_there) in &seen[1..] {
            assert!(
                !said.contains("recycled: 1"),
                "with the bin {name}, the file was recycled as usual, so the setting was not in effect \
                 and this has shown nothing: {said}"
            );
            assert!(*still_there, "with the bin {name}, THE FILE WAS DESTROYED. trash answered {said}");
            assert!(said.contains("NoBin"), "with the bin {name}, the file is still there, but trash answered {said}");
        }
        let _ = fs::remove_dir_all(&dir);
    }
}
