//! Every foreign call Sift makes.
//!
//! The rule for this file: a raw pointer or an `unsafe` block never leaves it.
//! Each public function takes and returns ordinary Rust types, and each `unsafe`
//! block carries a `SAFETY:` comment saying why that particular call is sound —
//! what is initialised, what outlives what, and who frees it.
//!
//! Bindings come from `windows-sys`, which is declarations only: there is no
//! wrapper layer between this file and Win32, so what the code below says is what
//! happens.

use sift_core::ports::{ClipboardError, ShellError, ShellVerb};
use sift_core::state::Place;
use std::ffi::{c_void, OsStr, OsString};
use std::io;
use std::marker::PhantomData;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::io::{AsRawHandle, RawHandle};
use std::path::{Path, PathBuf};
use std::ptr;
use std::thread;
use std::time::Duration;

use windows_sys::core::GUID;
use windows_sys::Win32::Foundation::{
    GetLastError, GlobalFree, ERROR_ACCESS_DENIED, ERROR_BAD_PATHNAME, ERROR_CANCELLED,
    ERROR_FILE_NOT_FOUND, ERROR_INVALID_NAME, ERROR_NO_ASSOCIATION, ERROR_PATH_NOT_FOUND,
};
use windows_sys::Win32::Storage::FileSystem::GetLogicalDrives;
use windows_sys::Win32::System::Com::{
    CoInitializeEx, CoTaskMemFree, CoUninitialize, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE,
};
use windows_sys::Win32::System::Console::{AttachConsole, ATTACH_PARENT_PROCESS};
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard,
    SetClipboardData,
};
use windows_sys::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE};
use windows_sys::Win32::UI::Shell::{
    FOLDERID_Desktop, FOLDERID_Documents, FOLDERID_Downloads, FOLDERID_Profile, ILCreateFromPathW,
    ILFree, SHGetKnownFolderPath, SHOpenFolderAndSelectItems, ShellExecuteExW, KF_FLAG_DONT_VERIFY,
    SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SHELLEXECUTEINFOW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

/// `CF_UNICODETEXT`: NUL-terminated UTF-16.
const CF_UNICODETEXT: u32 = 13;
/// The longest path Windows will hand back, in UTF-16 units.
const MAX_WIDE_PATH: usize = 32_768;

/// A NUL-terminated UTF-16 copy of `s`, or `None` if `s` itself contains a NUL —
/// which Win32 would read as the end of the string, silently acting on a
/// different path than the one asked for.
fn wide(s: &OsStr) -> Option<Vec<u16>> {
    let mut v: Vec<u16> = s.encode_wide().collect();
    if v.contains(&0) {
        return None;
    }
    v.push(0);
    Some(v)
}

fn last_error() -> u32 {
    // SAFETY: GetLastError has no preconditions; it reads a thread-local.
    unsafe { GetLastError() }
}

// ---- the console -----------------------------------------------------------------

/// Whether a standard stream is connected to something.
fn connected(handle: RawHandle) -> bool {
    // "No stream" is reported as null by some callers and as -1 by others.
    !handle.is_null() && handle as isize != -1
}

pub fn attach_parent_console() -> bool {
    // Output that already goes somewhere — a file, a pipe, a build log — is left
    // exactly as it is. Attaching a console to a process whose streams were
    // redirected can point them at the terminal instead, which would silently
    // empty the file the user asked for.
    if connected(io::stdout().as_raw_handle()) || connected(io::stderr().as_raw_handle()) {
        return false;
    }
    // SAFETY: no pointers are involved. The call fails harmlessly when the parent
    // has no console (started from Explorer) or one is already attached.
    unsafe { AttachConsole(ATTACH_PARENT_PROCESS) != 0 }
}

// ---- COM -----------------------------------------------------------------------

/// COM initialised on the current thread for as long as this value lives.
///
/// The shell activates handlers through COM, and some of them require a
/// single-threaded apartment, so every thread that makes a shell call enters one
/// first.
struct Apartment {
    /// Whether this value's `CoInitializeEx` must be balanced by `CoUninitialize`.
    entered: bool,
    /// COM initialisation belongs to the thread that did it. A raw pointer is
    /// neither `Send` nor `Sync`, so this marker makes the compiler refuse to
    /// move the value to another thread, where dropping it would unbalance both.
    _this_thread_only: PhantomData<*const ()>,
}

impl Apartment {
    fn enter() -> Apartment {
        let mode = (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32;
        // SAFETY: the reserved argument must be null and is; the call is valid on
        // any thread.
        let hr = unsafe { CoInitializeEx(ptr::null(), mode) };
        // S_OK and S_FALSE ("already initialised here") both count as a reference
        // that must be released. A negative result — RPC_E_CHANGED_MODE — means
        // the thread already belongs to a different apartment: COM is usable, and
        // it is not ours to uninitialise.
        Apartment { entered: hr >= 0, _this_thread_only: PhantomData }
    }
}

impl Drop for Apartment {
    fn drop(&mut self) {
        if self.entered {
            // SAFETY: balances the successful CoInitializeEx in `enter`, and on
            // the same thread: the value is not `Send` (see the marker field), so
            // it cannot have been moved to another one.
            unsafe { CoUninitialize() };
        }
    }
}

// ---- the shell -------------------------------------------------------------------

fn shell_error(code: u32) -> ShellError {
    match code {
        ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND => ShellError::NotFound,
        ERROR_INVALID_NAME | ERROR_BAD_PATHNAME => ShellError::InvalidPath,
        ERROR_ACCESS_DENIED => ShellError::AccessDenied,
        ERROR_NO_ASSOCIATION => ShellError::NoAssociation,
        // Win32 error codes are 16-bit in practice; a value that does not fit an
        // i32 is reported as the generic failure it is.
        other => ShellError::Os { code: i32::try_from(other).unwrap_or(i32::MAX) },
    }
}

/// The failure an `HRESULT` stands for. Results that merely wrap a Win32 code
/// (facility 7) are unwrapped, so they are classified exactly as the same code
/// from `GetLastError` would be.
fn shell_error_from_hresult(hr: i32) -> ShellError {
    const WIN32_FAILURE: u32 = 0x8007;
    let bits = hr as u32;
    if bits >> 16 == WIN32_FAILURE {
        shell_error(bits & 0xFFFF)
    } else {
        ShellError::Os { code: hr }
    }
}

/// `ShellExecuteExW` on `file` with `verb` (null for the default verb), started
/// in `dir` (null to inherit this process's directory).
fn execute(file: &[u16], verb: Option<&[u16]>, dir: Option<&[u16]>, mask: u32) -> Result<(), u32> {
    // SAFETY: SHELLEXECUTEINFOW is plain data — integers, raw pointers and a union
    // of handles — for which all-zero is a valid value (null pointers, no flags).
    let mut info: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
    info.cbSize = size_of::<SHELLEXECUTEINFOW>() as u32;
    info.fMask = mask;
    info.lpVerb = verb.map_or(ptr::null(), <[u16]>::as_ptr);
    info.lpFile = file.as_ptr();
    info.lpDirectory = dir.map_or(ptr::null(), <[u16]>::as_ptr);
    info.nShow = SW_SHOWNORMAL;
    // SAFETY: `info` is initialised with its size set, as the API requires. `file`,
    // `verb` and `dir` are NUL-terminated (see `wide`) and outlive the call. Every
    // other pointer field is null, which the API documents as "not supplied".
    let ok = unsafe { ShellExecuteExW(&mut info) };
    if ok != 0 {
        Ok(())
    } else {
        Err(last_error())
    }
}

/// What double-clicking does in Explorer.
fn open(file: &[u16], dir: Option<&[u16]>) -> Result<(), ShellError> {
    // NOASYNC: this thread ends as soon as the call returns, so the shell must
    // finish launching before it does. NO_UI: failures come back as codes for the
    // status bar instead of as message boxes owned by nobody.
    match execute(file, None, dir, SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI) {
        Ok(()) => Ok(()),
        Err(ERROR_NO_ASSOCIATION) => {
            // No program is registered for this type. The useful response is
            // Windows' own "Open with" chooser, which is what `openas` shows — and
            // this one must be allowed its UI, since the UI is the point.
            let verb: Vec<u16> = "openas\0".encode_utf16().collect();
            match execute(file, Some(&verb), dir, SEE_MASK_NOASYNC) {
                // Closing the chooser is a decision, not a failure.
                Ok(()) | Err(ERROR_CANCELLED) => Ok(()),
                Err(_) => Err(ShellError::NoAssociation),
            }
        }
        Err(code) => Err(shell_error(code)),
    }
}

/// Open an Explorer window with the item selected.
fn reveal(file: &[u16], path: &Path) -> Result<(), ShellError> {
    // SAFETY: `file` is NUL-terminated and outlives the call.
    let pidl = unsafe { ILCreateFromPathW(file.as_ptr()) };
    if pidl.is_null() {
        // The shell does not say why. Ask the file system, which does.
        return Err(match std::fs::symlink_metadata(path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => ShellError::NotFound,
            Err(e) if e.kind() == io::ErrorKind::PermissionDenied => ShellError::AccessDenied,
            _ => ShellError::Os { code: i32::try_from(last_error()).unwrap_or(i32::MAX) },
        });
    }
    // SAFETY: `pidl` is the valid item list just returned. A count of zero with a
    // null array is the documented way to say "select the item the list names".
    let hr = unsafe { SHOpenFolderAndSelectItems(pidl, 0, ptr::null(), 0) };
    // SAFETY: `pidl` came from ILCreateFromPathW, is not used again, and is freed
    // exactly once, on every path out of this function past the null check.
    unsafe { ILFree(pidl) };
    if hr >= 0 {
        Ok(())
    } else {
        Err(shell_error_from_hresult(hr))
    }
}

pub fn shell(verb: ShellVerb, path: &Path) -> Result<(), ShellError> {
    let file = wide(path.as_os_str()).ok_or(ShellError::InvalidPath)?;
    let _com = Apartment::enter();
    match verb {
        ShellVerb::Open => {
            // Start whatever opens in the item's own folder, as Explorer does: a
            // script that refers to the files beside it expects to be run there.
            // A path with no parent (a drive root) inherits ours.
            let dir = path.parent().filter(|p| !p.as_os_str().is_empty()).and_then(|p| wide(p.as_os_str()));
            open(&file, dir.as_deref())
        }
        ShellVerb::Reveal => reveal(&file, path),
    }
}

// ---- the clipboard ----------------------------------------------------------------

fn clipboard_error() -> ClipboardError {
    match last_error() {
        ERROR_ACCESS_DENIED => ClipboardError::Busy,
        code => ClipboardError::Os { code: i32::try_from(code).unwrap_or(i32::MAX) },
    }
}

/// The clipboard, open on this thread until dropped.
struct OpenedClipboard;

impl OpenedClipboard {
    fn open() -> Result<OpenedClipboard, ClipboardError> {
        // Only one program can have the clipboard open at a time, and clipboard
        // managers open it briefly whenever it changes. A short retry rides that
        // out; a program that holds it for longer gets reported as busy.
        for _ in 0..10 {
            // SAFETY: a null owner window is permitted; the clipboard is then
            // associated with the calling thread.
            if unsafe { OpenClipboard(ptr::null_mut()) } != 0 {
                return Ok(OpenedClipboard);
            }
            thread::sleep(Duration::from_millis(5));
        }
        Err(clipboard_error())
    }
}

impl Drop for OpenedClipboard {
    fn drop(&mut self) {
        // SAFETY: this value exists only if OpenClipboard succeeded on this thread.
        unsafe { CloseClipboard() };
    }
}

pub fn clipboard_set(text: &str) -> Result<(), ClipboardError> {
    let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let bytes = wide.len().checked_mul(2).ok_or(ClipboardError::TooLarge)?;
    let _open = OpenedClipboard::open()?;

    // SAFETY: the clipboard is open on this thread (`_open`).
    if unsafe { EmptyClipboard() } == 0 {
        return Err(clipboard_error());
    }
    // SAFETY: no preconditions; a null result is handled below.
    let mem = unsafe { GlobalAlloc(GMEM_MOVEABLE, bytes) };
    if mem.is_null() {
        return Err(ClipboardError::TooLarge);
    }
    // SAFETY: `mem` is a live movable block this thread just allocated.
    let dst = unsafe { GlobalLock(mem) }.cast::<u16>();
    if dst.is_null() {
        let e = clipboard_error();
        // SAFETY: the block is still ours; it was never handed to the system.
        unsafe { GlobalFree(mem) };
        return Err(e);
    }
    // SAFETY: `dst` addresses `bytes` writable bytes — exactly `wide.len()` u16s —
    // and global blocks are aligned for any scalar. The source is a live Vec of
    // that length, and a fresh allocation cannot overlap it.
    unsafe {
        ptr::copy_nonoverlapping(wide.as_ptr(), dst, wide.len());
        GlobalUnlock(mem);
    }
    // SAFETY: the clipboard is open, and `mem` is an unlocked movable block
    // holding NUL-terminated UTF-16, which is what CF_UNICODETEXT requires.
    if unsafe { SetClipboardData(CF_UNICODETEXT, mem) }.is_null() {
        let e = clipboard_error();
        // SAFETY: on failure the system did not take ownership of the block.
        unsafe { GlobalFree(mem) };
        return Err(e);
    }
    // On success the system owns `mem`. Freeing it here would be a double free.
    Ok(())
}

pub fn clipboard_get() -> Result<String, ClipboardError> {
    // SAFETY: no preconditions.
    if unsafe { IsClipboardFormatAvailable(CF_UNICODETEXT) } == 0 {
        return Err(ClipboardError::NotText);
    }
    let _open = OpenedClipboard::open()?;
    // SAFETY: the clipboard is open on this thread (`_open`).
    let mem = unsafe { GetClipboardData(CF_UNICODETEXT) };
    if mem.is_null() {
        return Err(ClipboardError::NotText);
    }
    // SAFETY: `mem` is a clipboard-owned global block, valid while the clipboard
    // stays open, which `_open` guarantees until this function returns.
    let src = unsafe { GlobalLock(mem) }.cast::<u16>().cast_const();
    if src.is_null() {
        return Err(clipboard_error());
    }
    // SAFETY: GlobalSize reports the size in bytes of the block `src` points into,
    // so `src` is readable for `units` u16s. The slice is dropped before the
    // unlock, and the text is copied out into an owned String.
    let text = unsafe {
        let units = GlobalSize(mem) / 2;
        let all = std::slice::from_raw_parts(src, units);
        // Stop at the terminator; if a misbehaving source left none, the block
        // size is the bound.
        let len = all.iter().position(|&u| u == 0).unwrap_or(units);
        let text = String::from_utf16_lossy(&all[..len]);
        GlobalUnlock(mem);
        text
    };
    Ok(text)
}

// ---- places ------------------------------------------------------------------------

fn known_folder(id: &GUID) -> Option<PathBuf> {
    let mut raw: *mut u16 = ptr::null_mut();
    // DONT_VERIFY: return the configured path even if the folder is missing; the
    // caller decides what to do about that.
    let flags = KF_FLAG_DONT_VERIFY as u32;
    // SAFETY: `id` is a valid GUID; a null token means the current user; `raw` is
    // a valid place to store the result pointer.
    let hr = unsafe { SHGetKnownFolderPath(id, flags, ptr::null_mut(), &mut raw) };
    let path = if hr >= 0 && !raw.is_null() {
        // SAFETY: on success `raw` is a NUL-terminated UTF-16 string. Reading
        // stops at the terminator, with the longest possible Windows path as a
        // bound in case it is missing.
        let units = unsafe {
            let len = (0..MAX_WIDE_PATH).take_while(|&i| *raw.add(i) != 0).count();
            std::slice::from_raw_parts(raw, len)
        };
        Some(PathBuf::from(OsString::from_wide(units)))
    } else {
        None
    };
    // SAFETY: the string must be freed with CoTaskMemFree whether or not the call
    // succeeded, and CoTaskMemFree accepts null. `units` above is not used past
    // this point: the PathBuf owns its own copy.
    unsafe { CoTaskMemFree(raw.cast::<c_void>()) };
    path
}

fn drives() -> Vec<PathBuf> {
    // SAFETY: no preconditions; returns a bit mask of drive letters.
    let mask = unsafe { GetLogicalDrives() };
    (0..26u8)
        .filter(|i| mask & (1u32 << i) != 0)
        .map(|i| PathBuf::from(format!("{}:\\", char::from(b'A' + i))))
        .collect()
}

pub fn places() -> Vec<Place> {
    let mut out = Vec::new();
    let folders: [(&str, &GUID); 4] = [
        ("Home", &FOLDERID_Profile),
        ("Desktop", &FOLDERID_Desktop),
        ("Documents", &FOLDERID_Documents),
        ("Downloads", &FOLDERID_Downloads),
    ];
    for (label, id) in folders {
        // A known folder that is configured but absent is left out: a sidebar
        // entry that fails when clicked is worse than no entry.
        if let Some(path) = known_folder(id).filter(|p| p.is_dir()) {
            out.push(Place { label: label.to_string(), path });
        }
    }
    for root in drives() {
        // Drives are listed without being touched: probing an empty card reader
        // or a disconnected network letter can block for seconds.
        let label = root.to_string_lossy().trim_end_matches('\\').to_string();
        out.push(Place { label, path: root });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_containing_a_nul_is_refused_rather_than_truncated() {
        // Win32 would stop reading at the NUL and act on "C:\\safe" instead.
        assert_eq!(wide(OsStr::new("C:\\safe\0\\..\\other")), None);
        assert_eq!(wide(OsStr::new("ab")), Some(vec![u16::from(b'a'), u16::from(b'b'), 0]));
        assert_eq!(wide(OsStr::new("")), Some(vec![0]));
        assert_eq!(shell(ShellVerb::Open, Path::new("C:\\a\0b")), Err(ShellError::InvalidPath));
        assert_eq!(shell(ShellVerb::Reveal, Path::new("C:\\a\0b")), Err(ShellError::InvalidPath));
    }

    #[test]
    fn a_missing_stream_is_told_apart_from_a_connected_one() {
        assert!(!connected(ptr::null_mut()));
        assert!(!connected(usize::MAX as RawHandle), "INVALID_HANDLE_VALUE is not a stream");
        assert!(connected(4 as RawHandle));
        // Under the test harness the output is captured, so it is connected, and
        // attaching must decline rather than take it over.
        if connected(io::stdout().as_raw_handle()) || connected(io::stderr().as_raw_handle()) {
            assert!(!attach_parent_console());
        }
    }

    #[test]
    fn win32_codes_are_classified() {
        assert_eq!(shell_error(ERROR_FILE_NOT_FOUND), ShellError::NotFound);
        assert_eq!(shell_error(ERROR_PATH_NOT_FOUND), ShellError::NotFound);
        assert_eq!(shell_error(ERROR_ACCESS_DENIED), ShellError::AccessDenied);
        assert_eq!(shell_error(ERROR_NO_ASSOCIATION), ShellError::NoAssociation);
        assert_eq!(shell_error(ERROR_INVALID_NAME), ShellError::InvalidPath);
        assert_eq!(shell_error(8), ShellError::Os { code: 8 });
        assert_eq!(shell_error(u32::MAX), ShellError::Os { code: i32::MAX });
    }

    #[test]
    fn an_hresult_wrapping_a_win32_code_is_unwrapped() {
        let hresult = |bits: u32| i32::from_ne_bytes(bits.to_ne_bytes());
        // HRESULT_FROM_WIN32(ERROR_FILE_NOT_FOUND) and (ERROR_ACCESS_DENIED).
        assert_eq!(shell_error_from_hresult(hresult(0x8007_0002)), ShellError::NotFound);
        assert_eq!(shell_error_from_hresult(hresult(0x8007_0005)), ShellError::AccessDenied);
        // E_FAIL wraps nothing, and is passed through whole.
        let e_fail = hresult(0x8000_4005);
        assert_eq!(shell_error_from_hresult(e_fail), ShellError::Os { code: e_fail });
    }

    #[test]
    fn drive_roots_are_well_formed() {
        let all = drives();
        assert!(!all.is_empty(), "a running Windows has at least a system drive");
        for root in &all {
            let text = root.to_string_lossy();
            let bytes = text.as_bytes();
            assert_eq!(bytes.len(), 3, "{text}");
            assert!(bytes[0].is_ascii_uppercase() && &bytes[1..] == b":\\", "{text}");
        }
    }
}
