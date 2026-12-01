//! Win32 shell integration. Nothing here is called on a platform without it; the
//! module compiles to stubs elsewhere so the rest of the crate stays portable.
//!
//! The rule from the brief that matters most: **no disk or network on the UI
//! thread.** Each of these runs on a worker and reports back through a channel.

use std::path::Path;

#[cfg(windows)]
pub mod imp {
    use super::*;
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::UI::Shell::{
        ShellExecuteW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    fn wide(s: &OsStr) -> Vec<u16> {
        let mut v: Vec<u16> = s.encode_wide().collect();
        v.push(0);
        v
    }

    /// Open a path with the shell's default verb. Returns the result as an OS
    /// error string rather than a bool, because the UI shows *why* it failed.
    pub fn open(path: &Path) -> Result<(), String> {
        let file = wide(path.as_os_str());
        let verb = wide(OsStr::new("open"));
        // SAFETY: both pointer arguments are NUL-terminated and outlive the call.
        let r = unsafe {
            ShellExecuteW(
                std::ptr::null_mut(),
                verb.as_ptr(),
                file.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                SW_SHOWNORMAL,
            )
        };
        // ShellExecuteW returns a value > 32 on success.
        if r as isize > 32 {
            Ok(())
        } else {
            Err(format!("ShellExecute(open) failed: {}", r as isize))
        }
    }

    /// "Show in Explorer" — the shell verb, not a path join, so it also works for
    /// network and virtual paths.
    pub fn reveal(path: &Path) -> Result<(), String> {
        let target = if path.is_dir() { path } else { path.parent().unwrap_or(path) };
        let file = wide(target.as_os_str());
        let verb = wide(OsStr::new("explore"));
        // SAFETY: as above.
        let r = unsafe {
            ShellExecuteW(
                std::ptr::null_mut(),
                verb.as_ptr(),
                file.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                SW_SHOWNORMAL,
            )
        };
        if r as isize > 32 {
            Ok(())
        } else {
            Err(format!("ShellExecute(explore) failed: {}", r as isize))
        }
    }

    /// The real Windows context menu, including third-party verbs (7-Zip, Git,
    /// "Send to", cloud placeholders). This is the one thing a browser cannot do
    /// and the whole reason the shell is native.
    ///
    /// The correct entry point is `IContextMenu::QueryContextMenu` +
    /// `TrackPopupMenuEx` + `InvokeCommand` over the menu returned by
    /// `IShellFolder::GetUIObjectOf`. `ShellExecuteEx` with the `openas` verb —
    /// what this file used in its first draft — opens the "Open with" dialog
    /// instead, which is a different feature that merely looks adjacent.
    ///
    /// Until that is implemented, this returns a typed error rather than a
    /// plausible-looking no-op, so the UI cannot claim it did something it did
    /// not. `reveal` is the honest fallback.
    pub fn context_menu(_path: &Path, _hwnd: usize) -> Result<(), String> {
        Err("native context menu not implemented: needs IContextMenu; use reveal".into())
    }


}

#[cfg(not(windows))]
pub mod imp {
    use super::*;
    pub fn open(_path: &Path) -> Result<(), String> {
        Err("shell verbs are Windows-only".into())
    }
    pub fn reveal(_path: &Path) -> Result<(), String> {
        Err("shell verbs are Windows-only".into())
    }
    pub fn context_menu(_path: &Path, _hwnd: usize) -> Result<(), String> {
        Err("shell verbs are Windows-only".into())
    }
}

pub use imp::*;
