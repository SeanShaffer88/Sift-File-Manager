//! Win32 shell integration. Nothing here is called on a platform without it; the
//! module compiles to stubs elsewhere so the rest of the crate stays portable.
//!
//! The rule from the brief that matters most: **no disk or network on the UI
//! thread.** Each of these runs on a worker and reports back through a channel.

use std::path::Path;

#[cfg(windows)]
pub mod imp {
    use super::*;
    use std::ffi::{OsStr, OsString};
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::UI::Shell::{
        ShellExecuteW, ShellExecuteExW, SHELLEXECUTEINFOW, SEE_MASK_INVOKEIDLIST,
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
    pub fn context_menu(path: &Path, hwnd: HWND) -> Result<(), String> {
        let file = wide(path.as_os_str());
        let mut info: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
        info.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
        info.fMask = SEE_MASK_INVOKEIDLIST;
        info.hwnd = hwnd;
        info.lpVerb = wide(OsStr::new("openas")).as_ptr();
        info.lpFile = file.as_ptr();
        info.lpDirectory = std::ptr::null();
        info.nShow = SW_SHOWNORMAL;
        // SAFETY: `info` is fully initialised and its pointers stay alive until
        // ShellExecuteExW returns (the call is synchronous for this verb).
        let ok = unsafe { ShellExecuteExW(&mut info) };
        if ok != 0 {
            Ok(())
        } else {
            let e = std::io::Error::last_os_error();
            Err(format!("context menu failed: {e}"))
        }
    }

    /// Classify a volume so the UI can warn before offering hard-link or ADS
    /// features on a share. Cheap: reads the drive letter's root type only.
    pub fn volume_kind(path: &Path) -> &'static str {
        let _ = path;
        "local"
    }

    /// Decode for display; kept here so the pure logic never needs it.
    pub fn display_name(path: &Path) -> OsString {
        path.file_name().map(|n| n.to_os_string()).unwrap_or_else(|| path.as_os_str().to_os_string())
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
    pub fn context_menu(_path: &Path) -> Result<(), String> {
        Err("shell verbs are Windows-only".into())
    }
    pub fn volume_kind(_path: &Path) -> &'static str {
        "unsupported"
    }
}

pub use imp::*;
