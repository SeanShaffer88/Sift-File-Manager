//! The desktop adapter: the registry, the user's folders, shortcuts, dialogs.
//!
//! On Windows these run against the real things — the current user's registry
//! (under a scratch key of their own), the shell's shortcut object, and a task
//! dialog that is created and then presses its own button. Elsewhere, each
//! operation says it is unsupported.

use sift_platform::desktop::{self, Dialog, Dismiss, Icon, RegistryValue, Reply, ShortcutSpec, UserFolder};
use std::io;
use std::sync::atomic::{AtomicUsize, Ordering};

/// A name nobody else is using: this process, and a counter within it.
fn unique(tag: &str) -> String {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    format!("sift-test-{tag}-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::SeqCst))
}

#[cfg(not(windows))]
#[test]
fn off_windows_every_operation_says_it_is_unsupported() {
    let key = format!("Software\\{}", unique("off"));
    let unsupported = |r: io::Result<()>| r.unwrap_err().kind() == io::ErrorKind::Unsupported;
    assert!(unsupported(desktop::registry_write(&key, "n", RegistryValue::Number(1))));
    assert!(unsupported(desktop::registry_read_text(&key, "n").map(|_| ())));
    assert!(unsupported(desktop::registry_delete_key(&key).map(|_| ())));

    let dir = std::env::temp_dir();
    let link = dir.join(format!("{}.lnk", unique("off")));
    let spec = ShortcutSpec { link: &link, target: &dir, start_in: &dir, description: "x" };
    assert!(unsupported(desktop::create_shortcut(&spec)));
    assert!(!link.exists(), "nothing was written");

    for which in [UserFolder::Programs, UserFolder::StartMenuPrograms, UserFolder::LocalAppData] {
        assert_eq!(desktop::user_folder(which), None);
    }

    let question = Dialog {
        title: "t",
        heading: "h",
        body: "b",
        icon: Icon::Information,
        buttons: &["Go"],
        dismiss: Dismiss::Cancel,
        answer_itself: Some(Reply::Button(0)),
    };
    assert!(unsupported(desktop::dialog(&question).map(|_| ())));
    assert!(!desktop::task_dialogs_available());
    assert!(!desktop::restrict_library_search());
}

#[test]
fn a_key_outside_the_users_software_key_is_refused_on_every_system() {
    for key in ["", "Software", "Environment", r"System\CurrentControlSet\Services", r"Software\\x"] {
        let err = desktop::registry_delete_key(key).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidInput, "{key:?}");
        let err = desktop::registry_write(key, "n", RegistryValue::Number(1)).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidInput, "{key:?}");
    }
}

#[cfg(windows)]
mod on_windows {
    use super::*;
    use sift_platform::desktop::Shown;
    use std::fs;
    use std::path::Path;
    use std::time::Duration;

    /// A registry key of this test's own, removed when the test ends however
    /// it ends.
    struct ScratchKey(String);

    impl ScratchKey {
        fn new(tag: &str) -> ScratchKey {
            ScratchKey(format!("Software\\{}", unique(tag)))
        }
    }

    impl Drop for ScratchKey {
        fn drop(&mut self) {
            let _ = desktop::registry_delete_key(&self.0);
        }
    }

    #[test]
    fn what_is_written_to_the_registry_reads_back_and_the_key_can_be_removed() {
        let key = ScratchKey::new("roundtrip");
        // Nothing there to begin with: neither the value nor the key.
        assert_eq!(desktop::registry_read_text(&key.0, "Name").unwrap(), None);
        assert!(!desktop::registry_delete_key(&key.0).unwrap(), "the key does not exist yet");

        desktop::registry_write(&key.0, "Name", RegistryValue::Text("Sift")).unwrap();
        desktop::registry_write(&key.0, "Size", RegistryValue::Number(4200)).unwrap();
        assert_eq!(desktop::registry_read_text(&key.0, "Name").unwrap().as_deref(), Some("Sift"));
        // The key is there now, and a value that was never written is still absent.
        assert_eq!(desktop::registry_read_text(&key.0, "Other").unwrap(), None);

        // Writing again replaces; an empty string is a value, not an absence.
        desktop::registry_write(&key.0, "Name", RegistryValue::Text("")).unwrap();
        assert_eq!(desktop::registry_read_text(&key.0, "Name").unwrap().as_deref(), Some(""));

        assert!(desktop::registry_delete_key(&key.0).unwrap());
        assert_eq!(desktop::registry_read_text(&key.0, "Name").unwrap(), None);
        assert!(!desktop::registry_delete_key(&key.0).unwrap(), "already gone");
    }

    #[test]
    fn text_survives_the_registry_whatever_script_it_is_in() {
        let key = ScratchKey::new("text");
        // A path with a space, quotes round it, and names from four scripts.
        for text in [
            r#""C:\Users\Ada Lovelace\AppData\Local\Programs\Sift\uninstall.exe" --uninstall"#,
            "Ærøskøbing — Ελληνικά — Кириллица — 文件管理器 — 😀",
            "x",
        ] {
            desktop::registry_write(&key.0, "Text", RegistryValue::Text(text)).unwrap();
            assert_eq!(desktop::registry_read_text(&key.0, "Text").unwrap().as_deref(), Some(text));
        }
        // Long enough that the size has to be asked for, not guessed.
        let long = "é".repeat(5000);
        desktop::registry_write(&key.0, "Long", RegistryValue::Text(&long)).unwrap();
        assert_eq!(desktop::registry_read_text(&key.0, "Long").unwrap().as_deref(), Some(long.as_str()));
    }

    #[test]
    fn a_number_is_not_handed_back_as_text() {
        let key = ScratchKey::new("number");
        desktop::registry_write(&key.0, "Size", RegistryValue::Number(7)).unwrap();
        // There, but not text: an error, not "absent" and not a made-up string.
        assert!(desktop::registry_read_text(&key.0, "Size").is_err());
    }

    #[test]
    fn a_key_that_has_subkeys_is_not_removed() {
        let key = ScratchKey::new("tree");
        let child = format!("{}\\Child", key.0);
        desktop::registry_write(&child, "n", RegistryValue::Number(1)).unwrap();

        // The operation removes one key. It is not a way to remove a tree.
        assert!(desktop::registry_delete_key(&key.0).is_err());
        desktop::registry_write(&child, "s", RegistryValue::Text("still here")).unwrap();
        assert_eq!(desktop::registry_read_text(&child, "s").unwrap().as_deref(), Some("still here"));

        assert!(desktop::registry_delete_key(&child).unwrap());
        assert!(desktop::registry_delete_key(&key.0).unwrap());
    }

    #[test]
    fn the_users_folders_are_real_and_related_as_expected() {
        let local = desktop::user_folder(UserFolder::LocalAppData).expect("local app data");
        let programs = desktop::user_folder(UserFolder::Programs).expect("user programs");
        let menu = desktop::user_folder(UserFolder::StartMenuPrograms).expect("start menu programs");
        for folder in [&local, &programs, &menu] {
            assert!(folder.is_absolute(), "{}", folder.display());
        }
        assert!(local.is_dir(), "{}", local.display());
        assert!(menu.is_dir(), "{}", menu.display());
        // The programs folder is inside the local one. It need not exist yet:
        // nothing may have been installed for this user.
        assert!(programs.starts_with(&local), "{} is not under {}", programs.display(), local.display());
        assert_ne!(programs, local);
        assert!(menu.ends_with(Path::new("Start Menu").join("Programs")), "{}", menu.display());
    }

    /// The first twenty bytes of every shell link: the header's size, then the
    /// class identifier of the shortcut object ([MS-SHLLINK] 2.1).
    const LINK_HEADER: [u8; 20] =
        [0x4c, 0, 0, 0, 0x01, 0x14, 0x02, 0, 0, 0, 0, 0, 0xc0, 0, 0, 0, 0, 0, 0, 0x46];

    fn contains(haystack: &[u8], needle: &[u8]) -> bool {
        haystack.windows(needle.len()).any(|window| window == needle)
    }

    fn utf16(text: &str) -> Vec<u8> {
        text.encode_utf16().flat_map(u16::to_le_bytes).collect()
    }

    #[test]
    fn a_shortcut_is_written_by_the_shell_and_can_be_written_again() {
        let dir = std::env::temp_dir().join(unique("shortcut"));
        fs::create_dir_all(&dir).unwrap();
        let link = dir.join("Sift test.lnk");
        // The target need not exist for a shortcut to be made to it.
        let target = dir.join("first target.exe");

        let spec = ShortcutSpec { link: &link, target: &target, start_in: &dir, description: "Sift, a file manager" };
        desktop::create_shortcut(&spec).expect("create the shortcut");
        let bytes = fs::read(&link).expect("the shortcut file");
        assert_eq!(&bytes[..20], LINK_HEADER, "not a shell link");
        // The description is stored as text, and the target's name appears in
        // it one way or another. What the shell makes of the whole is checked
        // from outside, by asking the shell to read a shortcut the setup
        // program wrote: see .github/scripts/check-installer.ps1.
        assert!(contains(&bytes, &utf16("Sift, a file manager")), "the description is not in the file");
        assert!(
            contains(&bytes, &utf16("first target.exe")) || contains(&bytes, b"first target.exe"),
            "the target's name is not in the file"
        );

        // Again, over the top, to somewhere else.
        let other = dir.join("second target.exe");
        desktop::create_shortcut(&ShortcutSpec { target: &other, ..spec }).expect("replace the shortcut");
        let bytes = fs::read(&link).expect("the shortcut file");
        assert_eq!(&bytes[..20], LINK_HEADER);
        assert!(contains(&bytes, &utf16("second target.exe")) || contains(&bytes, b"second target.exe"));
        assert!(!contains(&bytes, &utf16("first target.exe")) && !contains(&bytes, b"first target.exe"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_shortcut_into_a_folder_that_is_not_there_is_an_error() {
        let missing = std::env::temp_dir().join(unique("no-such-folder"));
        let link = missing.join("x.lnk");
        let here = std::env::temp_dir();
        let spec = ShortcutSpec { link: &link, target: &here, start_in: &here, description: "x" };
        assert!(desktop::create_shortcut(&spec).is_err());
        assert!(!missing.exists(), "the folder was not created as a side effect");
    }

    /// If a dialog that was meant to answer itself does not, the test would
    /// wait for a person who is not there. End the process instead, loudly.
    fn give_up_after(limit: Duration, what: &'static str) {
        std::thread::spawn(move || {
            std::thread::sleep(limit);
            eprintln!("FAIL: {what} was still waiting after {limit:?}; ending the test process");
            std::process::exit(101);
        });
    }

    #[test]
    fn this_test_program_has_the_manifest_that_task_dialogs_need() {
        // build.rs links it into the integration tests. Without it every
        // dialog test below would be testing the fallback.
        assert!(desktop::task_dialogs_available());
    }

    #[test]
    fn a_task_dialog_is_shown_and_reports_the_button_that_was_pressed() {
        give_up_after(Duration::from_secs(120), "a dialog");

        // The shapes the setup program uses: a question with one button of its
        // own and Cancel; a message with an offer and Close; a message alone.
        //
        // Two of them ask for the program's own icon, and this test program
        // has none: it carries a manifest and nothing else. Windows will not
        // show a task dialog whose icon is missing, so these are also the case
        // of a program built without its resources, which must still be able to
        // ask its question.
        let question = Dialog {
            title: "Sift Setup (test)",
            heading: "Install Sift 0.0.0?",
            body: "It will be installed for you only, in\nC:\\Users\\Someone With A Long Name\\AppData\\Local\\Programs\\Sift\nwith a shortcut in the Start menu.",
            icon: Icon::App,
            buttons: &["Install"],
            dismiss: Dismiss::Cancel,
            answer_itself: None,
        };
        let offer = Dialog {
            heading: "Sift 0.0.0 is installed.",
            body: "It is in the Start menu.",
            icon: Icon::Information,
            buttons: &["Open Sift"],
            dismiss: Dismiss::Close,
            ..question
        };
        let message = Dialog { heading: "Sift could not be installed.", icon: Icon::Error, buttons: &[], ..offer };
        let warning = Dialog { heading: "Sift seems to be running.", icon: Icon::Warning, buttons: &["Try again"], ..question };
        let two = Dialog { buttons: &["First", "Second"], ..question };

        let cases: [(&str, Dialog<'_>, Reply); 9] = [
            ("the question, accepted", question, Reply::Button(0)),
            ("the question, cancelled", question, Reply::Dismissed),
            ("the offer, taken", offer, Reply::Button(0)),
            ("the offer, closed", offer, Reply::Dismissed),
            ("the message, closed", message, Reply::Dismissed),
            ("the warning, retried", warning, Reply::Button(0)),
            ("the warning, cancelled", warning, Reply::Dismissed),
            ("two buttons, the second", two, Reply::Button(1)),
            ("two buttons, the first", two, Reply::Button(0)),
        ];
        for (what, dialog, answer) in cases {
            let dialog = Dialog { answer_itself: Some(answer), ..dialog };
            let (reply, shown) = desktop::dialog(&dialog).unwrap_or_else(|e| panic!("{what}: {e}"));
            assert_eq!(shown, Shown::TaskDialog, "{what}");
            assert_eq!(reply, answer, "{what}");
        }
    }

    #[test]
    fn text_with_a_nul_in_it_is_refused_before_any_window_appears() {
        let bad = Dialog {
            title: "t",
            heading: "h\0idden",
            body: "b",
            icon: Icon::Information,
            buttons: &["Go"],
            dismiss: Dismiss::Cancel,
            answer_itself: Some(Reply::Button(0)),
        };
        assert_eq!(desktop::dialog(&bad).unwrap_err().kind(), io::ErrorKind::InvalidInput);
    }

    #[test]
    fn restricting_the_library_search_can_be_asked_for() {
        // It changes where this process looks for libraries from here on,
        // which no test here depends on. That it reports success is all that
        // can be said from inside; what it protects against is a file planted
        // beside the program, which a test would have to plant.
        assert!(desktop::restrict_library_search());
    }
}
