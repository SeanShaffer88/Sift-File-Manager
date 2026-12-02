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

use crate::desktop::{Dialog, Dismiss, Icon, RegistryValue, Reply, ShortcutSpec, Shown, UserFolder};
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

use windows_sys::core::{GUID, HRESULT, PCWSTR};
use windows_sys::Win32::Foundation::{
    GetLastError, GlobalFree, BOOL, ERROR_ACCESS_DENIED, ERROR_BAD_PATHNAME, ERROR_CANCELLED,
    ERROR_FILE_NOT_FOUND, ERROR_INVALID_NAME, ERROR_NO_ASSOCIATION, ERROR_PATH_NOT_FOUND, ERROR_SUCCESS, HMODULE,
    HWND, LPARAM, S_OK, WPARAM,
};
use windows_sys::Win32::Storage::FileSystem::GetLogicalDrives;
use windows_sys::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_INPROC_SERVER,
    COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE,
};
use windows_sys::Win32::System::Console::{AttachConsole, ATTACH_PARENT_PROCESS};
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard,
    SetClipboardData,
};
use windows_sys::Win32::System::LibraryLoader::{
    FindResourceW, GetModuleHandleW, GetProcAddress, LoadLibraryExW, SetDefaultDllDirectories,
    LOAD_LIBRARY_SEARCH_SYSTEM32,
};
use windows_sys::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE};
use windows_sys::Win32::System::Registry::{
    RegDeleteKeyW, RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_DWORD, REG_SZ, RRF_RT_REG_SZ,
};
use windows_sys::Win32::UI::Controls::{
    TASKDIALOGCONFIG, TASKDIALOG_BUTTON, TASKDIALOG_NOTIFICATIONS, TDCBF_CANCEL_BUTTON, TDCBF_CLOSE_BUTTON,
    TDF_ALLOW_DIALOG_CANCELLATION, TDF_CALLBACK_TIMER, TDF_SIZE_TO_CONTENT, TDM_CLICK_BUTTON, TDN_TIMER,
    TD_ERROR_ICON, TD_INFORMATION_ICON, TD_WARNING_ICON,
};
use windows_sys::Win32::UI::Shell::{
    FOLDERID_Desktop, FOLDERID_Documents, FOLDERID_Downloads, FOLDERID_LocalAppData, FOLDERID_Profile,
    FOLDERID_Programs, FOLDERID_UserProgramFiles, ILCreateFromPathW, ILFree, SHGetKnownFolderPath,
    SHOpenFolderAndSelectItems, ShellExecuteExW, ShellLink, KF_FLAG_DONT_VERIFY, SEE_MASK_FLAG_NO_UI,
    SEE_MASK_NOASYNC, SHELLEXECUTEINFOW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    MessageBoxW, SendMessageW, IDCANCEL, IDCLOSE, IDOK, IDYES, MB_ICONERROR, MB_ICONINFORMATION, MB_ICONWARNING,
    MB_OK, MB_OKCANCEL, MB_SETFOREGROUND, MB_YESNO, RT_GROUP_ICON, SW_SHOWNORMAL,
};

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

pub fn output_is_connected() -> bool {
    connected(io::stdout().as_raw_handle()) || connected(io::stderr().as_raw_handle())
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

// ---- errors, for the setup program's side ------------------------------------------

/// A NUL-terminated UTF-16 copy of `s`, or an error if `s` contains a NUL.
fn wide_text(s: &str) -> io::Result<Vec<u16>> {
    wide(OsStr::new(s)).ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "the text contains a NUL character"))
}

fn wide_path(path: &Path) -> io::Result<Vec<u16>> {
    wide(path.as_os_str())
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "the path contains a NUL character"))
}

/// The error a Win32 code stands for, with Windows' own description of it.
fn win32_error(code: u32) -> io::Error {
    io::Error::from_raw_os_error(i32::try_from(code).unwrap_or(i32::MAX))
}

/// The error an `HRESULT` stands for. One that wraps a Win32 code (facility 7)
/// is unwrapped, so that "access is denied" from COM is the same error as
/// "access is denied" from anywhere else.
fn hresult_error(hr: HRESULT) -> io::Error {
    const WIN32_FAILURE: u32 = 0x8007;
    let bits = hr as u32;
    if bits >> 16 == WIN32_FAILURE {
        win32_error(bits & 0xFFFF)
    } else {
        io::Error::other(format!("Windows reported error 0x{bits:08X}"))
    }
}

// ---- the registry ------------------------------------------------------------------
//
// Always the current user's hive, and always by a key's full name in one call:
// no key handle is ever opened here, so there is none to leak or to close twice.

pub fn registry_write(key: &str, name: &str, value: RegistryValue<'_>) -> io::Result<()> {
    let key = wide_text(key)?;
    let name = wide_text(name)?;
    let text: Vec<u16>;
    let number: [u8; 4];
    let (kind, data, size): (u32, *const c_void, usize) = match value {
        RegistryValue::Text(s) => {
            text = wide_text(s)?;
            // The size of a string value includes its terminator.
            (REG_SZ, text.as_ptr().cast(), text.len() * 2)
        }
        RegistryValue::Number(n) => {
            number = n.to_le_bytes();
            (REG_DWORD, number.as_ptr().cast(), number.len())
        }
    };
    let size =
        u32::try_from(size).map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "the value is too long"))?;
    // SAFETY: `key` and `name` are NUL-terminated and outlive the call. `data`
    // points at `size` readable bytes — the whole of `text`, terminator
    // included, or the four bytes of `number` — and both live to the end of
    // this function.
    let code = unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr(), kind, data, size) };
    if code == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(win32_error(code))
    }
}

pub fn registry_read_text(key: &str, name: &str) -> io::Result<Option<String>> {
    let key = wide_text(key)?;
    let name = wide_text(name)?;

    let mut bytes: u32 = 0;
    // SAFETY: `key` and `name` are NUL-terminated and outlive the call. A null
    // buffer asks only how large the value is, which is written to `bytes`.
    let code = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_SZ,
            ptr::null_mut(),
            ptr::null_mut(),
            &mut bytes,
        )
    };
    match code {
        ERROR_SUCCESS => {}
        ERROR_FILE_NOT_FOUND => return Ok(None),
        other => return Err(win32_error(other)),
    }

    // In UTF-16 units, rounded up, and one more for the terminator the call
    // guarantees to write.
    let mut buffer = vec![0u16; (bytes as usize).div_ceil(2) + 1];
    let mut bytes = u32::try_from(buffer.len() * 2)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "the value is too long"))?;
    // SAFETY: as above, and `buffer` is writable for `bytes` bytes, which is
    // its whole length; a Vec<u16> is aligned for anything the call stores.
    let code = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_SZ,
            ptr::null_mut(),
            buffer.as_mut_ptr().cast(),
            &mut bytes,
        )
    };
    match code {
        ERROR_SUCCESS => {}
        // Removed between the two calls.
        ERROR_FILE_NOT_FOUND => return Ok(None),
        other => return Err(win32_error(other)),
    }
    let units = (bytes as usize / 2).min(buffer.len());
    let len = buffer[..units].iter().position(|&u| u == 0).unwrap_or(units);
    Ok(Some(String::from_utf16_lossy(&buffer[..len])))
}

pub fn registry_delete_key(key: &str) -> io::Result<bool> {
    let key = wide_text(key)?;
    // SAFETY: `key` is NUL-terminated and outlives the call. This call deletes
    // one key and fails if it has subkeys; it does not remove a tree.
    match unsafe { RegDeleteKeyW(HKEY_CURRENT_USER, key.as_ptr()) } {
        ERROR_SUCCESS => Ok(true),
        ERROR_FILE_NOT_FOUND => Ok(false),
        other => Err(win32_error(other)),
    }
}

// ---- shortcuts ---------------------------------------------------------------------
//
// A shortcut is written by the shell's own `ShellLink` object, through two COM
// interfaces. `windows-sys` declares functions and constants but not
// interfaces, so their tables are declared here, in the order the Windows SDK
// gives them (`IShellLinkW` in ShObjIdl_core.h, `IPersistFile` in ObjIdl.h).
// An entry that is never called is declared as a gap of the same size, which
// keeps the ones that are called at their right places.

/// A table entry that is not called from here.
type Unused = usize;

/// `{000214F9-0000-0000-C000-000000000046}`
const IID_ISHELLLINKW: GUID = GUID::from_u128(0x000214f9_0000_0000_c000_000000000046);
/// `{0000010B-0000-0000-C000-000000000046}`
const IID_IPERSISTFILE: GUID = GUID::from_u128(0x0000010b_0000_0000_c000_000000000046);

/// The three entries every COM interface's table begins with.
#[repr(C)]
struct UnknownTable {
    query_interface: unsafe extern "system" fn(this: *mut c_void, iid: *const GUID, out: *mut *mut c_void) -> HRESULT,
    add_ref: Unused,
    release: unsafe extern "system" fn(this: *mut c_void) -> u32,
}

#[repr(C)]
struct ShellLinkTable {
    unknown: UnknownTable,
    get_path: Unused,
    get_id_list: Unused,
    set_id_list: Unused,
    get_description: Unused,
    set_description: unsafe extern "system" fn(this: *mut c_void, text: PCWSTR) -> HRESULT,
    get_working_directory: Unused,
    set_working_directory: unsafe extern "system" fn(this: *mut c_void, dir: PCWSTR) -> HRESULT,
    get_arguments: Unused,
    set_arguments: Unused,
    get_hotkey: Unused,
    set_hotkey: Unused,
    get_show_cmd: Unused,
    set_show_cmd: Unused,
    get_icon_location: Unused,
    set_icon_location: Unused,
    set_relative_path: Unused,
    resolve: Unused,
    set_path: unsafe extern "system" fn(this: *mut c_void, file: PCWSTR) -> HRESULT,
}

#[repr(C)]
struct PersistFileTable {
    unknown: UnknownTable,
    get_class_id: Unused,
    is_dirty: Unused,
    load: Unused,
    save: unsafe extern "system" fn(this: *mut c_void, file: PCWSTR, remember: BOOL) -> HRESULT,
    save_completed: Unused,
    get_cur_file: Unused,
}

/// One reference to a COM object, given back when this is dropped.
struct ComObject(*mut c_void);

impl ComObject {
    /// The object's table of functions, read as a `T`.
    ///
    /// # Safety
    /// The pointer must have been obtained for the interface whose table `T`
    /// describes.
    unsafe fn table<T>(&self) -> &T {
        // SAFETY: an interface pointer points at a pointer to the interface's
        // table, and the table lives at least as long as the object, which
        // this value keeps alive. That it has `T`'s layout is the caller's
        // promise.
        unsafe { &**self.0.cast::<*const T>() }
    }
}

impl Drop for ComObject {
    fn drop(&mut self) {
        // SAFETY: every interface's table begins with these three entries, so
        // reading it as `UnknownTable` is right whatever the interface. This
        // value owns exactly one reference and gives back exactly one.
        unsafe {
            let unknown: &UnknownTable = self.table();
            (unknown.release)(self.0);
        }
    }
}

fn succeeded(hr: HRESULT) -> io::Result<()> {
    if hr >= 0 {
        Ok(())
    } else {
        Err(hresult_error(hr))
    }
}

pub fn create_shortcut(spec: &ShortcutSpec<'_>) -> io::Result<()> {
    let link = wide_path(spec.link)?;
    let target = wide_path(spec.target)?;
    let start_in = wide_path(spec.start_in)?;
    let description = wide_text(spec.description)?;

    // Declared first so that it is dropped last: both objects below must be
    // released before COM is left.
    let _com = Apartment::enter();

    let mut raw: *mut c_void = ptr::null_mut();
    // SAFETY: both identifiers are valid for the call; a null outer object
    // means no aggregation; `raw` is a valid place for the result.
    let hr = unsafe { CoCreateInstance(&ShellLink, ptr::null_mut(), CLSCTX_INPROC_SERVER, &IID_ISHELLLINKW, &mut raw) };
    succeeded(hr)?;
    if raw.is_null() {
        return Err(io::Error::other("the shell gave no shortcut object"));
    }
    let shell_link = ComObject(raw);
    // SAFETY: the object was created for IID_ISHELLLINKW.
    let table: &ShellLinkTable = unsafe { shell_link.table() };
    // SAFETY, for the three calls: `shell_link` is alive, and each string is
    // NUL-terminated and outlives the call, which copies it.
    succeeded(unsafe { (table.set_path)(shell_link.0, target.as_ptr()) })?;
    succeeded(unsafe { (table.set_working_directory)(shell_link.0, start_in.as_ptr()) })?;
    succeeded(unsafe { (table.set_description)(shell_link.0, description.as_ptr()) })?;

    let mut raw: *mut c_void = ptr::null_mut();
    // SAFETY: `shell_link` is alive, the identifier is valid, and `raw` is a
    // valid place for the result. On success the result is a new reference.
    let hr = unsafe { (table.unknown.query_interface)(shell_link.0, &IID_IPERSISTFILE, &mut raw) };
    succeeded(hr)?;
    if raw.is_null() {
        return Err(io::Error::other("the shortcut object cannot be saved to a file"));
    }
    let persist = ComObject(raw);
    // SAFETY: the pointer was obtained for IID_IPERSISTFILE.
    let table: &PersistFileTable = unsafe { persist.table() };
    // SAFETY: `persist` is alive and `link` is NUL-terminated and outlives the
    // call. The last argument says the file becomes the object's current one.
    succeeded(unsafe { (table.save)(persist.0, link.as_ptr(), 1) })
}

// ---- user folders ------------------------------------------------------------------

pub fn user_folder(which: UserFolder) -> Option<PathBuf> {
    known_folder(match which {
        UserFolder::Programs => &FOLDERID_UserProgramFiles,
        UserFolder::StartMenuPrograms => &FOLDERID_Programs,
        UserFolder::LocalAppData => &FOLDERID_LocalAppData,
    })
}

// ---- libraries ---------------------------------------------------------------------

pub fn restrict_library_search() -> bool {
    // SAFETY: no pointers are involved. From here on, a library that this
    // process asks for by bare name is looked for in the system folder only.
    unsafe { SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32) != 0 }
}

// ---- dialogs -----------------------------------------------------------------------
//
// `TaskDialogIndirect` is in version 6 of the common controls library, which a
// program gets only if its manifest asks for it. It is therefore looked up when
// it is needed rather than named as an import: a program that names a function
// its libraries do not have is not started at all, with an error from Windows
// that nobody can act on. Looked up, its absence is something to handle, and
// the plain message box handles it.

type TaskDialogIndirect = unsafe extern "system" fn(
    config: *const TASKDIALOGCONFIG,
    button: *mut i32,
    radio_button: *mut i32,
    verified: *mut BOOL,
) -> HRESULT;

/// The identifier of the first of a dialog's own buttons. Clear of the ones
/// Windows gives its standard buttons, which are all below 12.
const FIRST_BUTTON: i32 = 100;

/// The number of the icon group in the program's resources: the one the build
/// scripts write (`resgen::MAIN_ICON_GROUP_ID`).
const APP_ICON_GROUP: usize = 1;

fn task_dialog_indirect() -> Option<TaskDialogIndirect> {
    let library = wide(OsStr::new("comctl32.dll"))?;
    // SAFETY: the name is NUL-terminated and outlives the call; the file handle
    // must be null and is. The search is confined to the system folder, where
    // the manifest's request for version 6 still applies. The library is never
    // unloaded, so a function in it stays valid for the life of the process.
    let module = unsafe { LoadLibraryExW(library.as_ptr(), ptr::null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32) };
    if module.is_null() {
        return None;
    }
    // SAFETY: `module` is a loaded library and the name is NUL-terminated.
    let found = unsafe { GetProcAddress(module, c"TaskDialogIndirect".as_ptr().cast()) }?;
    // SAFETY: the function exported under this name has the signature above
    // (CommCtrl.h). Only the pointer's declared type changes.
    Some(unsafe { std::mem::transmute::<unsafe extern "system" fn() -> isize, TaskDialogIndirect>(found) })
}

pub fn task_dialogs_available() -> bool {
    task_dialog_indirect().is_some()
}

/// The identifier a task dialog reports for an answer.
fn button_id(reply: Reply, dismiss: Dismiss) -> i32 {
    match (reply, dismiss) {
        (Reply::Button(i), _) => FIRST_BUTTON.saturating_add(i32::try_from(i).unwrap_or(i32::MAX - FIRST_BUTTON)),
        (Reply::Dismissed, Dismiss::Cancel) => IDCANCEL,
        (Reply::Dismissed, Dismiss::Close) => IDCLOSE,
    }
}

/// The answer an identifier stands for, in a dialog with `buttons` buttons of
/// its own. Anything that is not one of them — Cancel, Close, Escape, the
/// window's close button — dismissed it.
fn reply_for(id: i32, buttons: usize) -> Reply {
    match id.checked_sub(FIRST_BUTTON).and_then(|i| usize::try_from(i).ok()) {
        Some(i) if i < buttons => Reply::Button(i),
        _ => Reply::Dismissed,
    }
}

/// Whether `module` has an icon group of this name among its resources.
fn has_icon_group(module: HMODULE, name: PCWSTR) -> bool {
    // SAFETY: `module` is a loaded module, or null for the process's own. The
    // name and the type are either real strings or, as here, numbers passed as
    // addresses, which is how a resource is named by number; nothing is read
    // through them. The result is a handle that is only compared with null.
    !unsafe { FindResourceW(module, name, RT_GROUP_ICON) }.is_null()
}

/// The task dialog's callback when it is to answer itself: on the first tick of
/// its timer, a fifth of a second after it appears, it presses the button whose
/// identifier it was given.
unsafe extern "system" fn press_own_button(
    window: HWND,
    notification: TASKDIALOG_NOTIFICATIONS,
    _w: WPARAM,
    _l: LPARAM,
    button: isize,
) -> HRESULT {
    if notification == TDN_TIMER {
        // SAFETY: `window` is the dialog this callback belongs to, which is
        // alive for as long as the callback is running. The message carries
        // two integers and no pointers.
        unsafe { SendMessageW(window, TDM_CLICK_BUTTON as u32, button as usize, 0) };
    }
    S_OK
}

fn task_dialog(show: TaskDialogIndirect, dialog: &Dialog<'_>) -> io::Result<Reply> {
    let title = wide_text(dialog.title)?;
    let heading = wide_text(dialog.heading)?;
    let body = wide_text(dialog.body)?;
    let labels = dialog.buttons.iter().map(|label| wide_text(label)).collect::<io::Result<Vec<_>>>()?;
    let buttons: Vec<TASKDIALOG_BUTTON> = labels
        .iter()
        .enumerate()
        .map(|(i, label)| TASKDIALOG_BUTTON {
            nButtonID: button_id(Reply::Button(i), dialog.dismiss),
            pszButtonText: label.as_ptr(),
        })
        .collect();

    // SAFETY: TASKDIALOGCONFIG is plain data — integers, raw pointers and
    // unions of the two — for which all-zero is a valid value: no owner
    // window, no text, no buttons, no callback.
    let mut config: TASKDIALOGCONFIG = unsafe { std::mem::zeroed() };
    config.cbSize = size_of::<TASKDIALOGCONFIG>() as u32;
    // SAFETY: a null name asks for the module the process was started from.
    // Nothing is retained.
    let module = unsafe { GetModuleHandleW(ptr::null()) };
    config.hInstance = module;
    // Escape and the window's close button count as the standard button.
    // Sized to its content: a path is one long word and would be cut off.
    config.dwFlags = TDF_ALLOW_DIALOG_CANCELLATION | TDF_SIZE_TO_CONTENT;
    config.dwCommonButtons = match dialog.dismiss {
        Dismiss::Cancel => TDCBF_CANCEL_BUTTON,
        Dismiss::Close => TDCBF_CLOSE_BUTTON,
    };
    config.pszWindowTitle = title.as_ptr();
    // Icon group 1 of this program's own resources. Where Windows expects a
    // resource's name it also accepts its number, passed as an address that is
    // not really one.
    let app_icon: PCWSTR = ptr::without_provenance(APP_ICON_GROUP);
    config.Anonymous1.pszMainIcon = match dialog.icon {
        Icon::App if has_icon_group(module, app_icon) => app_icon,
        // A program built without its resources has no such icon, and a task
        // dialog told to show an icon that is not there is not shown at all: the
        // call fails. A question with no picture beside it is still a question.
        Icon::App => ptr::null(),
        Icon::Information => TD_INFORMATION_ICON,
        Icon::Warning => TD_WARNING_ICON,
        Icon::Error => TD_ERROR_ICON,
    };
    config.pszMainInstruction = heading.as_ptr();
    config.pszContent = body.as_ptr();
    if !buttons.is_empty() {
        config.cButtons = u32::try_from(buttons.len())
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "too many buttons"))?;
        config.pButtons = buttons.as_ptr();
        config.nDefaultButton = FIRST_BUTTON;
    }
    if let Some(answer) = dialog.answer_itself {
        config.dwFlags |= TDF_CALLBACK_TIMER;
        config.pfCallback = Some(press_own_button);
        config.lpCallbackData = button_id(answer, dialog.dismiss) as isize;
    }

    let mut pressed: i32 = 0;
    // SAFETY: `config` has its size set and every pointer in it is either null
    // or addresses NUL-terminated text, or the button array, that outlives the
    // call (`title`, `heading`, `body`, `labels`, `buttons`). `pressed` is a
    // valid place for the answer; the two results not wanted are null, which
    // the function permits. The callback, if set, matches the type it is
    // declared with.
    let hr = unsafe { show(&config, &mut pressed, ptr::null_mut(), ptr::null_mut()) };
    succeeded(hr)?;
    Ok(reply_for(pressed, dialog.buttons.len()))
}

/// The same question as a plain message box, whose buttons Windows names.
fn message_box(dialog: &Dialog<'_>) -> io::Result<Reply> {
    // With one button of its own, that button becomes OK and the text says
    // what OK will do. With none, there is only something to read.
    let (text, style) = match dialog.buttons {
        [] => (format!("{}\n\n{}", dialog.heading, dialog.body), MB_OK),
        [only] => match dialog.dismiss {
            Dismiss::Cancel => {
                (format!("{}\n\n{}\n\nChoose OK to continue: {only}.", dialog.heading, dialog.body), MB_OKCANCEL)
            }
            Dismiss::Close => (format!("{}\n\n{}\n\n{only}?", dialog.heading, dialog.body), MB_YESNO),
        },
        _ => {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "a message box cannot offer more than one button of its own",
            ))
        }
    };
    let icon = match dialog.icon {
        Icon::App | Icon::Information => MB_ICONINFORMATION,
        Icon::Warning => MB_ICONWARNING,
        Icon::Error => MB_ICONERROR,
    };
    let text = wide_text(&text)?;
    let title = wide_text(dialog.title)?;
    // SAFETY: no owner window; both strings are NUL-terminated and outlive the
    // call.
    let pressed = unsafe { MessageBoxW(ptr::null_mut(), text.as_ptr(), title.as_ptr(), style | icon | MB_SETFOREGROUND) };
    match pressed {
        0 => Err(io::Error::last_os_error()),
        IDOK | IDYES if !dialog.buttons.is_empty() => Ok(Reply::Button(0)),
        _ => Ok(Reply::Dismissed),
    }
}

pub fn dialog(dialog: &Dialog<'_>) -> io::Result<(Reply, Shown)> {
    match task_dialog_indirect() {
        Some(show) => task_dialog(show, dialog).map(|reply| (reply, Shown::TaskDialog)),
        None => match dialog.answer_itself {
            // A message box has no way to press its own button, and one shown
            // on a machine with nobody at it waits for ever.
            Some(answer) => Ok((answer, Shown::Nothing)),
            None => message_box(dialog).map(|reply| (reply, Shown::MessageBox)),
        },
    }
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
    fn a_dialog_answer_and_its_button_number_convert_both_ways() {
        for dismiss in [Dismiss::Cancel, Dismiss::Close] {
            for i in 0..3 {
                let id = button_id(Reply::Button(i), dismiss);
                assert_eq!(id, FIRST_BUTTON + i as i32);
                assert_eq!(reply_for(id, 3), Reply::Button(i));
            }
            assert_eq!(reply_for(button_id(Reply::Dismissed, dismiss), 3), Reply::Dismissed);
        }
        assert_eq!(button_id(Reply::Dismissed, Dismiss::Cancel), IDCANCEL);
        assert_eq!(button_id(Reply::Dismissed, Dismiss::Close), IDCLOSE);
        // A number that is not one of the dialog's own buttons dismissed it:
        // one past the last, the standard ones, zero, and nonsense.
        for id in [FIRST_BUTTON + 3, IDOK, IDCANCEL, IDCLOSE, 0, -1, i32::MIN, i32::MAX] {
            assert_eq!(reply_for(id, 3), Reply::Dismissed, "{id}");
        }
        assert_eq!(reply_for(FIRST_BUTTON, 0), Reply::Dismissed, "a dialog with no buttons of its own");
        // Windows' standard buttons are all numbered below the first of ours.
        // Every one of these is a constant, so this is checked when the test is
        // compiled, not when it runs.
        const { assert!(IDOK < FIRST_BUTTON && IDCANCEL < FIRST_BUTTON && IDCLOSE < FIRST_BUTTON && IDYES < FIRST_BUTTON) };
        // An absurd position does not wrap round into a real button.
        assert_eq!(button_id(Reply::Button(usize::MAX), Dismiss::Cancel), i32::MAX);
    }

    #[test]
    fn an_hresult_becomes_an_ordinary_error() {
        let hresult = |bits: u32| i32::from_ne_bytes(bits.to_ne_bytes());
        // HRESULT_FROM_WIN32(ERROR_ACCESS_DENIED) and (ERROR_PATH_NOT_FOUND).
        assert_eq!(hresult_error(hresult(0x8007_0005)).kind(), io::ErrorKind::PermissionDenied);
        assert_eq!(hresult_error(hresult(0x8007_0003)).kind(), io::ErrorKind::NotFound);
        // E_FAIL wraps nothing and is reported by its number.
        let e = hresult_error(hresult(0x8000_4005));
        assert_eq!(e.kind(), io::ErrorKind::Other);
        assert!(e.to_string().contains("0x80004005"), "{e}");
        assert_eq!(win32_error(ERROR_FILE_NOT_FOUND).kind(), io::ErrorKind::NotFound);
        assert!(succeeded(0).is_ok() && succeeded(1).is_ok(), "S_OK and S_FALSE are both success");
        assert!(succeeded(hresult(0x8000_4005)).is_err());
    }

    #[test]
    fn the_com_tables_are_the_size_their_interfaces_are() {
        // One pointer per method: IUnknown has 3, IShellLinkW 18 more, and
        // IPersistFile (through IPersist) 6 more. A table that is the wrong
        // size has an entry missing or doubled, and every call after it lands
        // on the wrong function.
        let pointer = size_of::<usize>();
        assert_eq!(size_of::<UnknownTable>(), 3 * pointer);
        assert_eq!(size_of::<ShellLinkTable>(), 21 * pointer);
        assert_eq!(size_of::<PersistFileTable>(), 9 * pointer);
        assert_eq!(std::mem::offset_of!(ShellLinkTable, set_description), 7 * pointer);
        assert_eq!(std::mem::offset_of!(ShellLinkTable, set_working_directory), 9 * pointer);
        assert_eq!(std::mem::offset_of!(ShellLinkTable, set_path), 20 * pointer);
        assert_eq!(std::mem::offset_of!(PersistFileTable, save), 6 * pointer);
    }

    #[test]
    fn text_with_a_nul_in_it_never_reaches_the_registry_or_a_shortcut() {
        let invalid = |r: io::Result<()>| r.unwrap_err().kind() == io::ErrorKind::InvalidInput;
        assert!(invalid(registry_write("Software\\x\0y", "n", RegistryValue::Number(1))));
        assert!(invalid(registry_write("Software\\Sift-test", "n\0", RegistryValue::Number(1))));
        assert!(invalid(registry_write("Software\\Sift-test", "n", RegistryValue::Text("a\0b"))));
        assert!(invalid(registry_read_text("Software\\Sift-test", "n\0").map(|_| ())));
        assert!(invalid(registry_delete_key("Software\\x\0y").map(|_| ())));
        let here = Path::new("C:\\x");
        let bad = Path::new("C:\\a\0b");
        let spec = |link, target, start_in, description| ShortcutSpec { link, target, start_in, description };
        assert!(invalid(create_shortcut(&spec(bad, here, here, "d"))));
        assert!(invalid(create_shortcut(&spec(here, bad, here, "d"))));
        assert!(invalid(create_shortcut(&spec(here, here, bad, "d"))));
        assert!(invalid(create_shortcut(&spec(here, here, here, "d\0"))));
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
