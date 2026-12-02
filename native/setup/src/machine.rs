//! The machine, as `sift-install`'s ports, made of `sift-platform`'s functions.
//!
//! Each method here is one call with the types changed. If there is a decision
//! in this file, it is in the wrong file.

use sift_install::ports::{Host, Notice, Prompt, Shortcut, Tone, Ui, Value};
use sift_install::{text, Layout};
use sift_platform::desktop::{self, Dialog, Dismiss, Icon, RegistryValue, Reply, ShortcutSpec, UserFolder};
use std::io;

/// Where things go for the user running this program, as Windows reports it.
/// `None` if Windows does not say — which, off Windows, is always.
pub fn layout() -> Option<Layout> {
    let programs = desktop::user_folder(UserFolder::Programs)?;
    let start_menu = desktop::user_folder(UserFolder::StartMenuPrograms)?;
    // Where a running uninstaller may move itself to: the temporary folder,
    // and then the one under the user's local data, which is on the same drive
    // as the program even if the first has been pointed at another.
    let mut scratch = vec![std::env::temp_dir()];
    if let Some(local) = desktop::user_folder(UserFolder::LocalAppData) {
        let temp = local.join("Temp");
        if !scratch.contains(&temp) {
            scratch.push(temp);
        }
    }
    Some(Layout::for_user(&programs, &start_menu, scratch))
}

/// How this copy would ask its questions.
pub fn dialogs() -> &'static str {
    if desktop::task_dialogs_available() {
        "task dialog"
    } else {
        "message box"
    }
}

/// The registry and the shell.
pub struct Windows;

impl Host for Windows {
    fn set_values(&mut self, key: &str, values: &[(&str, Value)]) -> io::Result<()> {
        for (name, value) in values {
            let value = match value {
                Value::Text(text) => RegistryValue::Text(text),
                Value::Number(number) => RegistryValue::Number(*number),
            };
            desktop::registry_write(key, name, value)?;
        }
        Ok(())
    }

    fn text(&self, key: &str, name: &str) -> io::Result<Option<String>> {
        desktop::registry_read_text(key, name)
    }

    fn delete_key(&mut self, key: &str) -> io::Result<bool> {
        desktop::registry_delete_key(key)
    }

    fn create_shortcut(&mut self, shortcut: &Shortcut) -> io::Result<()> {
        desktop::create_shortcut(&ShortcutSpec {
            link: &shortcut.link,
            target: &shortcut.target,
            start_in: &shortcut.start_in,
            description: &shortcut.description,
        })
    }
}

/// A person, asked through dialogs.
pub struct Dialogs;

fn icon(tone: Tone) -> Icon {
    match tone {
        Tone::Plain | Tone::Good => Icon::App,
        Tone::Warning => Icon::Warning,
        Tone::Bad => Icon::Error,
    }
}

/// Show one dialog. `true` means its own button was chosen.
///
/// A dialog that cannot be shown counts as dismissed: nothing is installed or
/// removed on the strength of a question nobody saw.
fn show(heading: &str, body: &str, tone: Tone, button: Option<&str>, dismiss: Dismiss) -> bool {
    let buttons: &[&str] = button.as_ref().map_or(&[], std::slice::from_ref);
    let dialog =
        Dialog { title: text::TITLE, heading, body, icon: icon(tone), buttons, dismiss, answer_itself: None };
    match desktop::dialog(&dialog) {
        Ok((reply, _)) => reply == Reply::Button(0),
        Err(e) => {
            eprintln!("Sift Setup: {heading}\n{body}\n(This could not be shown in a window: {e})");
            false
        }
    }
}

impl Ui for Dialogs {
    fn confirm(&mut self, prompt: &Prompt) -> bool {
        show(&prompt.heading, &prompt.body, prompt.tone, Some(prompt.accept), Dismiss::Cancel)
    }

    fn retry(&mut self, prompt: &Prompt) -> bool {
        show(&prompt.heading, &prompt.body, prompt.tone, Some(prompt.accept), Dismiss::Cancel)
    }

    fn notify(&mut self, notice: &Notice) -> bool {
        show(&notice.heading, &notice.body, notice.tone, notice.offer, Dismiss::Close)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bad_news_does_not_wear_the_programs_icon() {
        assert_eq!(icon(Tone::Plain), Icon::App);
        assert_eq!(icon(Tone::Good), Icon::App);
        assert_eq!(icon(Tone::Warning), Icon::Warning);
        assert_eq!(icon(Tone::Bad), Icon::Error);
    }

    #[cfg(not(windows))]
    #[test]
    fn off_windows_there_is_nowhere_to_install_to() {
        assert_eq!(layout(), None);
        assert_eq!(dialogs(), "message box");
        let mut host = Windows;
        assert_eq!(host.text("Software\\Sift-test", "x").unwrap_err().kind(), io::ErrorKind::Unsupported);
        assert_eq!(host.delete_key("Software\\Sift-test").unwrap_err().kind(), io::ErrorKind::Unsupported);
        // And a question that cannot be shown is not a yes.
        let question = Prompt { heading: "h".into(), body: "b".into(), accept: "Go", tone: Tone::Plain };
        assert!(!Dialogs.confirm(&question));
        assert!(!Dialogs.retry(&question));
    }

    #[cfg(windows)]
    #[test]
    fn on_windows_the_layout_is_under_the_users_own_folders() {
        let layout = layout().expect("Windows reports the user's folders");
        let local = desktop::user_folder(UserFolder::LocalAppData).expect("local app data");
        assert!(layout.dir.starts_with(&local), "{} is not under {}", layout.dir.display(), local.display());
        assert!(layout.dir.ends_with("Programs\\Sift"), "{}", layout.dir.display());
        assert!(layout.shortcut.ends_with("Start Menu\\Programs\\Sift.lnk"), "{}", layout.shortcut.display());
        assert!(!layout.scratch.is_empty());
        for dir in &layout.scratch {
            assert!(dir.is_absolute(), "{}", dir.display());
        }
    }
}
