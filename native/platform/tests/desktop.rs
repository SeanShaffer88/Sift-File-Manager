//! The desktop adapter: dialogs.
//!
//! On Windows the dialog tests run against a real task dialog that is created
//! and then presses its own button. Elsewhere, showing one says it is
//! unsupported. The registry, shortcut and user-folder helpers that used to
//! live here were deleted with the functions themselves: nothing but their
//! own tests called them once the old setup program went.

use sift_platform::desktop::{self, Dialog, Dismiss, Icon, Reply};
use std::io;

/// A name nobody else is using: this process, and a counter within it.
//
// Not Windows only: on Windows this test shows a real task dialog — one
// with no buttons of its own that still asks to press button 0 — and, run
// beside the dialog tests below, it made TaskDialogIndirect fail there.
// The gate was dropped once, in the live-refresh cleanup; do not drop it
// again.
#[cfg(not(windows))]
#[test]
fn off_windows_every_operation_says_it_is_unsupported() {
    let kind = |error: io::Error| error.kind();
    let asked = Dialog {
        title: "t",
        heading: "Delete this?",
        body: "It goes to the Recycle Bin.",
        icon: Icon::Warning,
        buttons: &[],
        dismiss: Dismiss::Cancel,
        answer_itself: Some(Reply::Button(0)),
    };
    assert_eq!(kind(desktop::dialog(&asked).unwrap_err()), io::ErrorKind::Unsupported);
    assert!(!desktop::task_dialogs_available(), "no task dialogs off Windows");
    assert!(!desktop::restrict_library_search(), "nothing to restrict off Windows");
}

#[cfg(windows)]
mod on_windows {
    use super::*;
    use sift_platform::desktop::Shown;
    use std::time::Duration;

    /// End the test process if `what` is still waiting after `limit`: a
    /// dialog that never answers must fail the test, not hang the suite.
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

        // The shapes the shell asks in: a question with one button of its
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
