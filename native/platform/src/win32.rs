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

use crate::desktop::{Dialog, Dismiss, Icon, Reply, Shown};
use crate::watcher::{WaitOutcome, WatchHandle};
use sift_core::ops::misread_by_windows;
use sift_core::ports::{Cancel, ClipboardError, ClipboardFiles, ShellError, ShellVerb, TrashError, Trashed, WatchError};
use sift_core::state::Place;
use std::ffi::{c_void, OsStr, OsString};
use std::io;
use std::marker::PhantomData;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::io::{AsRawHandle, RawHandle};
use std::path::{Component, Path, PathBuf, Prefix};
use std::ptr;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use windows_sys::core::{GUID, HRESULT, PCWSTR};
use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, GlobalFree, BOOL, ERROR_ACCESS_DENIED, ERROR_BAD_PATHNAME, ERROR_CANCELLED,
    ERROR_FILE_NOT_FOUND, ERROR_INVALID_NAME, ERROR_NO_ASSOCIATION, ERROR_NOTIFY_ENUM_DIR, ERROR_OPERATION_ABORTED,
    ERROR_PATH_NOT_FOUND, ERROR_SUCCESS, E_ABORT, E_FAIL, E_NOINTERFACE, E_POINTER, HANDLE, HGLOBAL, HMODULE, HWND,
    INVALID_HANDLE_VALUE, LPARAM, S_OK, WAIT_OBJECT_0, WAIT_TIMEOUT, WPARAM,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, GetDiskFreeSpaceW, GetLogicalDrives, GetVolumeNameForVolumeMountPointW, GetVolumePathNameW,
    MoveFileExW, ReadDirectoryChangesW, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OVERLAPPED, FILE_LIST_DIRECTORY,
    FILE_NOTIFY_CHANGE_ATTRIBUTES, FILE_NOTIFY_CHANGE_CREATION, FILE_NOTIFY_CHANGE_DIR_NAME,
    FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_LAST_WRITE, FILE_NOTIFY_CHANGE_SIZE, FILE_SHARE_DELETE,
    FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows_sys::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL, COINIT_APARTMENTTHREADED,
    COINIT_DISABLE_OLE1DDE,
};
use windows_sys::Win32::System::Console::{AttachConsole, ATTACH_PARENT_PROCESS};
use windows_sys::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows_sys::Win32::System::Threading::{CreateEventW, ResetEvent, WaitForSingleObject};
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard,
    RegisterClipboardFormatW, SetClipboardData,
};
use windows_sys::Win32::System::LibraryLoader::{
    FindResourceW, GetModuleHandleW, GetProcAddress, LoadLibraryExW, SetDefaultDllDirectories,
    LOAD_LIBRARY_SEARCH_SYSTEM32,
};
use windows_sys::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE};
use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
use windows_sys::Win32::UI::Controls::{
    TASKDIALOGCONFIG, TASKDIALOG_BUTTON, TASKDIALOG_NOTIFICATIONS, TDCBF_CANCEL_BUTTON, TDCBF_CLOSE_BUTTON,
    TDF_ALLOW_DIALOG_CANCELLATION, TDF_CALLBACK_TIMER, TDF_SIZE_TO_CONTENT, TDM_CLICK_BUTTON, TDN_TIMER,
    TD_ERROR_ICON, TD_INFORMATION_ICON, TD_WARNING_ICON,
};
use windows_sys::Win32::UI::Shell::{
    DragQueryFileW, FOLDERID_Contacts, FOLDERID_Desktop, FOLDERID_Documents, FOLDERID_Downloads,
    FOLDERID_Favorites, FOLDERID_Links, FOLDERID_LocalAppData, FOLDERID_Music, FOLDERID_Pictures,
    FOLDERID_Profile, FOLDERID_ProgramData, FOLDERID_ProgramFiles, FOLDERID_ProgramFilesX86, FOLDERID_Public,
    FOLDERID_RoamingAppData, FOLDERID_SavedGames, FOLDERID_SavedSearches, FOLDERID_SkyDrive, FOLDERID_UserProfiles,
    FOLDERID_Videos, FOLDERID_Windows, FileOperation, ILCreateFromPathW, ILFree,
    SHCreateItemFromParsingName, SHGetKnownFolderPath, SHOpenFolderAndSelectItems, SHQueryRecycleBinW,
    ShellExecuteExW, FOFX_RECYCLEONDELETE, FOF_NO_UI, KF_FLAG_DONT_VERIFY, SEE_MASK_FLAG_NO_UI,
    SEE_MASK_INVOKEIDLIST, SEE_MASK_NOASYNC, SHELLEXECUTEINFOW, SHQUERYRBINFO, SIGDN_FILESYSPATH, TSF_DELETE_RECYCLE_IF_POSSIBLE,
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

/// Whether there is anything at `path` to ask the shell about.
///
/// Asked before the two verbs that are allowed their windows. For an item that
/// is not there the window the shell shows is a message box, owned by nobody,
/// on a thread that is waiting for it to be answered.
fn there(path: &Path) -> Result<(), ShellError> {
    match std::fs::symlink_metadata(path) {
        Ok(_) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Err(ShellError::NotFound),
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied => Err(ShellError::AccessDenied),
        Err(e) => Err(ShellError::Os { code: e.raw_os_error().unwrap_or(0) }),
    }
}

/// Windows' chooser of a program for a file: "How do you want to open this?"
fn open_with(file: &[u16], dir: Option<&[u16]>) -> Result<(), ShellError> {
    let verb: Vec<u16> = "openas\0".encode_utf16().collect();
    // No NO_UI: the chooser is the point. `open` asks for it the same way when
    // a file has no program at all.
    match execute(file, Some(&verb), dir, SEE_MASK_NOASYNC) {
        // Closing the chooser is a decision, not a failure.
        Ok(()) | Err(ERROR_CANCELLED) => Ok(()),
        Err(code) => Err(shell_error(code)),
    }
}

/// Windows' Properties for the item, as Explorer shows them.
fn properties(file: &[u16]) -> Result<(), ShellError> {
    let verb: Vec<u16> = "properties\0".encode_utf16().collect();
    // INVOKEIDLIST: "properties" is not a verb that any file type registers.
    // It belongs to the shell's own menu for the item, and this flag is what
    // sends the request there; without it the answer is that no program is
    // associated. NOASYNC, as everywhere here: the thread that asks ends when
    // the call returns, and the shell must have finished starting the dialog
    // by then. The dialog itself is the shell's, and stays.
    match execute(file, Some(&verb), None, SEE_MASK_INVOKEIDLIST | SEE_MASK_NOASYNC) {
        Ok(()) => Ok(()),
        Err(code) => Err(shell_error(code)),
    }
}

pub fn shell(verb: ShellVerb, path: &Path) -> Result<(), ShellError> {
    let file = wide(path.as_os_str()).ok_or(ShellError::InvalidPath)?;
    let _com = Apartment::enter();
    // Start whatever opens in the item's own folder, as Explorer does: a
    // script that refers to the files beside it expects to be run there.
    // A path with no parent (a drive root) inherits ours.
    let dir = || path.parent().filter(|p| !p.as_os_str().is_empty()).and_then(|p| wide(p.as_os_str()));
    match verb {
        ShellVerb::Open => open(&file, dir().as_deref()),
        ShellVerb::Reveal => reveal(&file, path),
        ShellVerb::OpenWith => {
            there(path)?;
            open_with(&file, dir().as_deref())
        }
        ShellVerb::Properties => {
            there(path)?;
            properties(&file)
        }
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

// ---- files on the clipboard ----------------------------------------------------------
//
// Explorer puts a list of files on the clipboard in two formats: the list
// itself (`CF_HDROP`), and a number that says whether they were copied or cut
// ("Preferred DropEffect"). Using the same two is what lets a file cut in
// Explorer be pasted in Sift, and the other way round.

/// `CF_HDROP`: a list of files.
const CF_HDROP: u32 = 15;
/// `DROPEFFECT_COPY | DROPEFFECT_LINK`, which is what Explorer writes for a copy.
const EFFECT_COPY: u32 = 1 | 4;
/// `DROPEFFECT_MOVE`: the files were cut.
const EFFECT_MOVE: u32 = 2;
/// The size of the header a `CF_HDROP` block begins with (`DROPFILES`).
const DROP_HEADER: usize = 20;

/// The number of the clipboard format that says whether files were copied or cut.
fn drop_effect_format() -> Result<u32, ClipboardError> {
    let name: Vec<u16> = "Preferred DropEffect\0".encode_utf16().collect();
    // SAFETY: `name` is NUL-terminated and outlives the call.
    match unsafe { RegisterClipboardFormatW(name.as_ptr()) } {
        0 => Err(clipboard_error()),
        format => Ok(format),
    }
}

/// The bytes of a `CF_HDROP` block: the header, then each path in UTF-16 with a
/// NUL after it, then one NUL more to end the list.
fn drop_list(paths: &[PathBuf]) -> Result<Vec<u8>, ClipboardError> {
    // A name that cannot be put in the list. An empty one would end the list
    // early, and one with a NUL in it would be read as two.
    let unlistable = || ClipboardError::Os { code: ERROR_INVALID_NAME as i32 };
    let mut out = Vec::with_capacity(DROP_HEADER + 2);
    out.extend_from_slice(&(DROP_HEADER as u32).to_le_bytes()); // pFiles: where the list begins
    out.extend_from_slice(&[0u8; 8]); // pt: a drop point, which a clipboard has none of
    out.extend_from_slice(&0u32.to_le_bytes()); // fNC
    out.extend_from_slice(&1u32.to_le_bytes()); // fWide: the list is UTF-16
    for path in paths {
        if path.as_os_str().is_empty() {
            return Err(unlistable());
        }
        let units = wide(path.as_os_str()).ok_or_else(unlistable)?;
        out.extend(units.iter().flat_map(|unit| unit.to_le_bytes()));
    }
    if paths.is_empty() {
        // No names at all: the list is one empty name, and then its end.
        out.extend_from_slice(&0u16.to_le_bytes());
    }
    out.extend_from_slice(&0u16.to_le_bytes());
    Ok(out)
}

/// A movable global block holding a copy of `bytes`, for the clipboard to take.
fn global_copy(bytes: &[u8]) -> Result<HGLOBAL, ClipboardError> {
    // SAFETY: no preconditions; a null result is handled below.
    let mem = unsafe { GlobalAlloc(GMEM_MOVEABLE, bytes.len()) };
    if mem.is_null() {
        return Err(ClipboardError::TooLarge);
    }
    // SAFETY: `mem` is a live movable block this thread just allocated.
    let dst = unsafe { GlobalLock(mem) }.cast::<u8>();
    if dst.is_null() {
        let e = clipboard_error();
        // SAFETY: the block is still ours; it was never handed to the system.
        unsafe { GlobalFree(mem) };
        return Err(e);
    }
    // SAFETY: `dst` addresses the `bytes.len()` writable bytes that were asked
    // for, and a fresh allocation cannot overlap the slice.
    unsafe {
        ptr::copy_nonoverlapping(bytes.as_ptr(), dst, bytes.len());
        GlobalUnlock(mem);
    }
    Ok(mem)
}

impl OpenedClipboard {
    /// Hand `bytes` to the clipboard as `format`.
    fn put(&self, format: u32, bytes: &[u8]) -> Result<(), ClipboardError> {
        let mem = global_copy(bytes)?;
        // SAFETY: the clipboard is open on this thread, which is what `self`
        // is, and `mem` is an unlocked movable block.
        if unsafe { SetClipboardData(format, mem) }.is_null() {
            let e = clipboard_error();
            // SAFETY: on failure the system did not take ownership of the block.
            unsafe { GlobalFree(mem) };
            return Err(e);
        }
        // On success the system owns `mem`.
        Ok(())
    }

    /// The number stored under `format`, or zero if there is none.
    fn number(&self, format: u32) -> u32 {
        // SAFETY: the clipboard is open on this thread (`self`).
        let mem = unsafe { GetClipboardData(format) };
        if mem.is_null() {
            return 0;
        }
        // SAFETY: `mem` is a clipboard-owned global block, valid while the
        // clipboard stays open, which `self` guarantees for this call.
        let src = unsafe { GlobalLock(mem) }.cast::<u8>().cast_const();
        if src.is_null() {
            return 0;
        }
        // SAFETY: the block is read only if it is at least four bytes long,
        // and without assuming any alignment.
        unsafe {
            let value = if GlobalSize(mem) >= 4 { src.cast::<u32>().read_unaligned() } else { 0 };
            GlobalUnlock(mem);
            value
        }
    }

    /// The clipboard's list of files and whether they were cut. No list is an
    /// empty one.
    fn files(&self, effect_format: u32) -> ClipboardFiles {
        // SAFETY: the clipboard is open on this thread (`self`).
        let drop = unsafe { GetClipboardData(CF_HDROP) };
        if drop.is_null() {
            return ClipboardFiles::default();
        }
        let mut paths = Vec::new();
        // SAFETY: `drop` is a clipboard-owned block in the `CF_HDROP` layout,
        // valid while the clipboard stays open. With the index all ones and no
        // buffer, the call returns how many files the list holds.
        let count = unsafe { DragQueryFileW(drop, u32::MAX, ptr::null_mut(), 0) };
        for i in 0..count {
            // SAFETY: as above. With no buffer, the call returns the length of
            // entry `i` in UTF-16 units, not counting its terminator.
            let len = unsafe { DragQueryFileW(drop, i, ptr::null_mut(), 0) } as usize;
            let Ok(room) = u32::try_from(len + 1) else { continue };
            let mut buf = vec![0u16; len + 1];
            // SAFETY: `buf` has room for `len` units and a terminator, and the
            // call is told exactly that.
            let got = unsafe { DragQueryFileW(drop, i, buf.as_mut_ptr(), room) } as usize;
            buf.truncate(got.min(len));
            let path = PathBuf::from(OsString::from_wide(&buf));
            // Anything can put a list here. A path that is not a full one
            // would be read against whatever folder this process is in.
            if path.is_absolute() {
                paths.push(path);
            }
        }
        let cut = self.number(effect_format) & EFFECT_MOVE != 0;
        ClipboardFiles { paths, cut }
    }
}

pub fn clipboard_set_files(paths: &[PathBuf], cut: bool) -> Result<(), ClipboardError> {
    let list = drop_list(paths)?;
    let effect = if cut { EFFECT_MOVE } else { EFFECT_COPY };
    let effect_format = drop_effect_format()?;
    let open = OpenedClipboard::open()?;
    // SAFETY: the clipboard is open on this thread (`open`).
    if unsafe { EmptyClipboard() } == 0 {
        return Err(clipboard_error());
    }
    // The list first. If the number could not follow it, the list would be
    // read as copied, which is the reading that moves nothing.
    open.put(CF_HDROP, &list)?;
    open.put(effect_format, &effect.to_le_bytes())
}

pub fn clipboard_get_files() -> Result<ClipboardFiles, ClipboardError> {
    let effect_format = drop_effect_format()?;
    let open = OpenedClipboard::open()?;
    Ok(open.files(effect_format))
}

pub fn clipboard_forget(paths: &[PathBuf]) -> Result<(), ClipboardError> {
    let effect_format = drop_effect_format()?;
    let open = OpenedClipboard::open()?;
    // While it is open here nobody else can change it, so what is compared is
    // what is emptied.
    let held = open.files(effect_format);
    if !held.cut || held.paths != paths {
        return Ok(());
    }
    // SAFETY: the clipboard is open on this thread (`open`).
    if unsafe { EmptyClipboard() } == 0 {
        return Err(clipboard_error());
    }
    Ok(())
}

// ---- places ------------------------------------------------------------------------

/// Take a path the shell allocated for its caller: copy it out and free it.
/// `ok` is whether the call that produced it succeeded.
///
/// # Safety
/// `raw` must be null, or a NUL-terminated UTF-16 string allocated with the COM
/// task allocator that nothing else will use or free.
unsafe fn take_shell_path(ok: bool, raw: *mut u16) -> Option<PathBuf> {
    let path = if ok && !raw.is_null() {
        // SAFETY: `raw` is a NUL-terminated UTF-16 string, by the caller's
        // promise. Reading stops at the terminator, with the longest possible
        // Windows path as a bound in case it is missing.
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

fn known_folder(id: &GUID) -> Option<PathBuf> {
    let mut raw: *mut u16 = ptr::null_mut();
    // DONT_VERIFY: return the configured path even if the folder is missing; the
    // caller decides what to do about that.
    let flags = KF_FLAG_DONT_VERIFY as u32;
    // SAFETY: `id` is a valid GUID; a null token means the current user; `raw` is
    // a valid place to store the result pointer.
    let hr = unsafe { SHGetKnownFolderPath(id, flags, ptr::null_mut(), &mut raw) };
    // SAFETY: `raw` is null or the string the call just allocated for us.
    unsafe { take_shell_path(hr >= 0, raw) }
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

/// The folders Windows keeps track of by where they are.
///
/// Each has an entry in the registry that says where it is. Explorer moves
/// one by changing that entry as well. A program that only moves the folder
/// leaves Windows looking for it where it was: the Desktop is empty, or
/// Pictures is made again, empty, the next time something asks for it. Sift
/// does not change those entries, so it is told which folders they are and
/// does not move them by dragging.
///
/// A folder that is configured and absent is still listed: nothing here is
/// opened, and a path that is not there matches no row.
pub fn fixed_folders() -> Vec<PathBuf> {
    let ids: [&GUID; 21] = [
        &FOLDERID_Profile,
        &FOLDERID_Desktop,
        &FOLDERID_Documents,
        &FOLDERID_Downloads,
        &FOLDERID_Music,
        &FOLDERID_Pictures,
        &FOLDERID_Videos,
        &FOLDERID_Contacts,
        &FOLDERID_Favorites,
        &FOLDERID_Links,
        &FOLDERID_SavedGames,
        &FOLDERID_SavedSearches,
        &FOLDERID_SkyDrive,
        &FOLDERID_RoamingAppData,
        &FOLDERID_LocalAppData,
        &FOLDERID_Public,
        &FOLDERID_UserProfiles,
        &FOLDERID_ProgramData,
        &FOLDERID_ProgramFiles,
        &FOLDERID_ProgramFilesX86,
        &FOLDERID_Windows,
    ];
    ids.into_iter().filter_map(known_folder).collect()
}

// ---- errors ------------------------------------------------------------------------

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
// Read here, and never written: the size of a drive's Recycle Bin is kept
// in it, and is wanted before anything is handed to the bin (see the file
// operations below). Always the current user's hive, and always by a key's
// full name in one call: no key handle is ever opened here, so there is
// none to leak or to close twice.

/// A number kept in the registry, or `None` if it is not there, is not a
/// number, or could not be read.
fn registry_read_number(key: &str, name: &str) -> Option<u32> {
    let key = wide_text(key).ok()?;
    let name = wide_text(name).ok()?;
    let mut number = 0u32;
    let mut bytes = size_of::<u32>() as u32;
    // SAFETY: `key` and `name` are NUL-terminated and outlive the call. The
    // flags admit a 32-bit number and nothing else, `number` is four writable
    // bytes aligned for one, and `bytes` says so.
    let code = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_DWORD,
            ptr::null_mut(),
            ptr::from_mut(&mut number).cast(),
            &mut bytes,
        )
    };
    (code == ERROR_SUCCESS && bytes as usize == size_of::<u32>()).then_some(number)
}

// ---- COM objects -------------------------------------------------------------------
//
// The shell's objects are used through COM interfaces. `windows-sys`
// declares functions and constants but not interfaces, so their tables are
// declared here and with the code that uses them, in the order the Windows
// SDK gives them. An entry that is never called is declared as a gap of the
// same size, which keeps the ones that are called at their right places.

/// A table entry that is not called from here.
type Unused = usize;

/// The three entries every COM interface's table begins with.
#[repr(C)]
struct UnknownTable {
    query_interface: unsafe extern "system" fn(this: *mut c_void, iid: *const GUID, out: *mut *mut c_void) -> HRESULT,
    add_ref: Unused,
    release: unsafe extern "system" fn(this: *mut c_void) -> u32,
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

// ---- libraries ---------------------------------------------------------------------

pub fn restrict_library_search() -> bool {
    // SAFETY: no pointers are involved. From here on, a library that this
    // process asks for by bare name is looked for in the system folder only.
    unsafe { SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32) != 0 }
}

// ---- watching a folder -------------------------------------------------------------
//
// `ReadDirectoryChangesW`, overlapped, with an event of our own in the
// OVERLAPPED. The overlapped form is what makes the wait ours to time out
// or to stop: the synchronous form returns when something changes and not
// before, so a watch on a quiet folder could never be given up, and a
// burst could not be gathered against a clock.

/// The size of the buffer change records are read into.
const WATCH_BUFFER_BYTES: usize = 16 * 1024;

/// How long one wait sleeps at a time. The watch itself is the system's,
/// event-driven throughout; this is only how promptly a wait notices that
/// it has been stopped, or that its time is up.
const WATCH_SLICE_MS: u32 = 50;

/// Why a watch could not be opened, or a wait on one failed, from the code
/// Windows gave.
fn watch_error(path: &Path, code: u32) -> WatchError {
    match code {
        ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND => WatchError::NotFound { path: path.to_path_buf() },
        ERROR_ACCESS_DENIED => WatchError::AccessDenied { path: path.to_path_buf() },
        _ => {
            let error = io::Error::from_raw_os_error(i32::try_from(code).unwrap_or(i32::MAX));
            WatchError::Io { path: path.to_path_buf(), kind: error.kind(), message: error.to_string() }
        }
    }
}

/// Open a watch on `dir`: the system's answer to "tell me when this folder
/// changes", as a [`WatchHandle`].
pub fn open_watch(dir: &Path, stop: Cancel) -> Result<Box<dyn WatchHandle>, WatchError> {
    Ok(Box::new(DirWatch::open(dir, stop)?))
}

/// A watch on one folder, open for as long as this value lives.
pub struct DirWatch {
    dir: PathBuf,
    folder: HANDLE,
    /// The event the OVERLAPPED carries, and a wait waits on.
    event: HANDLE,
    overlapped: OVERLAPPED,
    /// Where the system writes the records of what changed. Nothing here
    /// reads them: that something changed is the whole of what the watch
    /// reports. `u32` so the buffer is aligned as the records are.
    buffer: Vec<u32>,
    stop: Cancel,
    /// A read is outstanding. It must be completed or abandoned before the
    /// buffer or the OVERLAPPED is touched again, and before either handle
    /// is closed: `wait`, `abandon` and `drop` between them see to it.
    pending: bool,
}

// SAFETY: a watch is opened on the thread that asks for it and moved once,
// to the thread that waits on it; from there it is touched only through
// `&mut` by that thread, and dropped there. Its handles are its own, and
// no other value in the program names them.
unsafe impl Send for DirWatch {}

impl DirWatch {
    fn open(dir: &Path, stop: Cancel) -> Result<DirWatch, WatchError> {
        let wide = wide_path(dir).map_err(|e| WatchError::Io {
            path: dir.to_path_buf(),
            kind: e.kind(),
            message: e.to_string(),
        })?;
        // SAFETY: `wide` is NUL-terminated and outlives the call. Listing
        // the folder is the only access asked for; the sharing asked for is
        // the widest there is, so that what is being watched is never what
        // stops something else changing it. BACKUP_SEMANTICS is what a
        // handle to a folder, rather than to a file, requires.
        let folder = unsafe {
            CreateFileW(
                wide.as_ptr(),
                FILE_LIST_DIRECTORY,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                ptr::null(),
                OPEN_EXISTING,
                FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OVERLAPPED,
                ptr::null_mut(),
            )
        };
        if folder == INVALID_HANDLE_VALUE {
            return Err(watch_error(dir, last_error()));
        }
        // SAFETY: no name and no security attributes; a manual-reset event,
        // because more than the read's completion is waited on with it and
        // it is reset by hand before each read.
        let event = unsafe { CreateEventW(ptr::null(), 1, 0, ptr::null()) };
        if event.is_null() {
            let code = last_error();
            // SAFETY: `folder` was opened just above and is closed exactly here.
            unsafe { CloseHandle(folder) };
            return Err(watch_error(dir, code));
        }
        // SAFETY: OVERLAPPED is plain data — integers, a union of a pointer
        // and two integers, and a handle — for which all-zero is valid.
        let mut overlapped: OVERLAPPED = unsafe { std::mem::zeroed() };
        overlapped.hEvent = event;
        Ok(DirWatch {
            dir: dir.to_path_buf(),
            folder,
            event,
            overlapped,
            buffer: vec![0; WATCH_BUFFER_BYTES / size_of::<u32>()],
            stop,
            pending: false,
        })
    }

    /// Start the read the next wait will wait on.
    fn issue(&mut self) -> Result<(), WatchError> {
        // SAFETY: the event is this watch's own. Resetting it before the
        // read that will set it keeps a completion of the last read from
        // being taken for this one's.
        unsafe { ResetEvent(self.event) };
        let filter = FILE_NOTIFY_CHANGE_FILE_NAME
            | FILE_NOTIFY_CHANGE_DIR_NAME
            | FILE_NOTIFY_CHANGE_SIZE
            | FILE_NOTIFY_CHANGE_LAST_WRITE
            | FILE_NOTIFY_CHANGE_ATTRIBUTES
            | FILE_NOTIFY_CHANGE_CREATION;
        // SAFETY: the buffer is WATCH_BUFFER_BYTES of writable memory owned
        // by this value, and the OVERLAPPED is owned by it too; neither is
        // touched again until the read has completed or been abandoned,
        // which `wait` guarantees before it returns and `abandon` before
        // anything else. Only this folder is watched, not the folders in
        // it: a change inside one of those does not change this listing.
        let ok = unsafe {
            ReadDirectoryChangesW(
                self.folder,
                self.buffer.as_mut_ptr().cast(),
                WATCH_BUFFER_BYTES as u32,
                0,
                filter,
                ptr::null_mut(),
                &mut self.overlapped,
                None,
            )
        };
        if ok == 0 {
            Err(watch_error(&self.dir, last_error()))
        } else {
            self.pending = true;
            Ok(())
        }
    }

    /// Give up the read that is outstanding, and wait until it is over.
    /// Only then are the buffer and the OVERLAPPED this watch's own again.
    fn abandon(&mut self) {
        if !self.pending {
            return;
        }
        // SAFETY: both name this watch's own read on its own handle.
        unsafe { CancelIoEx(self.folder, &self.overlapped) };
        let mut moved = 0u32;
        // SAFETY: the last argument waits, so when this returns the read is
        // finished with the buffer, whatever its outcome was.
        unsafe { GetOverlappedResult(self.folder, ptr::addr_of!(self.overlapped), &mut moved, 1) };
        self.pending = false;
    }
}

impl WatchHandle for DirWatch {
    fn wait(&mut self, timeout: Option<Duration>) -> WaitOutcome {
        if !self.pending {
            if let Err(error) = self.issue() {
                return WaitOutcome::Failed(error);
            }
        }
        let deadline = timeout.map(|t| Instant::now() + t);
        loop {
            if self.stop.is_cancelled() {
                self.abandon();
                return WaitOutcome::Stopped;
            }
            let slice = match deadline {
                None => WATCH_SLICE_MS,
                Some(at) => {
                    let left = at.saturating_duration_since(Instant::now());
                    if left.is_zero() {
                        self.abandon();
                        return WaitOutcome::TimedOut;
                    }
                    u32::try_from(left.as_millis()).unwrap_or(WATCH_SLICE_MS).clamp(1, WATCH_SLICE_MS)
                }
            };
            // SAFETY: the event is this watch's own and outlives the call.
            let rc = unsafe { WaitForSingleObject(self.event, slice) };
            if rc == WAIT_OBJECT_0 {
                let mut moved = 0u32;
                // SAFETY: the event says the read is complete, so its
                // result can be taken without waiting; the OVERLAPPED and
                // the buffer are this watch's own.
                let ok = unsafe { GetOverlappedResult(self.folder, ptr::addr_of!(self.overlapped), &mut moved, 0) };
                self.pending = false;
                if ok == 0 {
                    return match last_error() {
                        // The changes outran the buffer. Nothing was read,
                        // and nothing needs to be: the folder is read again
                        // in full either way.
                        ERROR_NOTIFY_ENUM_DIR => WaitOutcome::Overflow,
                        ERROR_OPERATION_ABORTED => WaitOutcome::Stopped,
                        code => WaitOutcome::Failed(watch_error(&self.dir, code)),
                    };
                }
                // A completed read that brought nothing back is the other
                // way the system says the changes outran the buffer.
                return if moved == 0 { WaitOutcome::Overflow } else { WaitOutcome::Changed };
            }
            if rc != WAIT_TIMEOUT {
                let code = last_error();
                self.abandon();
                return WaitOutcome::Failed(watch_error(&self.dir, code));
            }
        }
    }
}

impl Drop for DirWatch {
    fn drop(&mut self) {
        self.abandon();
        // SAFETY: both handles are this watch's own, opened by it, and are
        // closed exactly here, with no read outstanding.
        unsafe {
            CloseHandle(self.event);
            CloseHandle(self.folder);
        }
    }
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

// ---- renaming without replacing ----------------------------------------------------

/// The length, in UTF-16 units with the terminator, from which a path is handed
/// to Windows in its long form. Below it the short form always fits.
const LONG_FORM_FROM: usize = 248;

/// The long form of an ordinary full path: `\\?\C:\…` for a drive and
/// `\\?\UNC\server\share\…` for a share. `None` for anything else, a path
/// already in a long form included.
///
/// Windows takes the long form exactly as it is written, at any length, so
/// what the short form *means* has to be settled first: `.` and `..` are
/// resolved, and what Windows would drop from the short form is dropped.
fn long_form(path: &Path) -> Option<PathBuf> {
    let full = std::path::absolute(path).ok()?;
    let mut parts = full.components();
    let mut out = OsString::new();
    match parts.next()? {
        Component::Prefix(prefix) => match prefix.kind() {
            Prefix::Disk(_) => {
                out.push(r"\\?\");
                out.push(prefix.as_os_str());
            }
            Prefix::UNC(server, share) => {
                out.push(r"\\?\UNC\");
                out.push(server);
                out.push(r"\");
                out.push(share);
            }
            _ => return None,
        },
        _ => return None,
    }
    for part in parts {
        match part {
            Component::RootDir => {}
            Component::Normal(name) => {
                out.push(r"\");
                out.push(name);
            }
            _ => return None,
        }
    }
    Some(PathBuf::from(out))
}

/// `path` as NUL-terminated UTF-16, in its long form if it is too long for the
/// short one.
fn wide_at_any_length(path: &Path) -> io::Result<Vec<u16>> {
    let short = wide_path(path)?;
    if short.len() < LONG_FORM_FROM {
        return Ok(short);
    }
    match long_form(path) {
        Some(long) => wide_path(&long),
        None => Ok(short),
    }
}

pub fn rename_no_replace(from: &Path, to: &Path) -> io::Result<()> {
    let from = wide_at_any_length(from)?;
    let to = wide_at_any_length(to)?;
    // SAFETY: both strings are NUL-terminated and outlive the call. The flags
    // are none: without "replace existing" a name that is taken is an error,
    // and without "copy allowed" so is another drive.
    if unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), 0) } != 0 {
        Ok(())
    } else {
        Err(win32_error(last_error()))
    }
}

// ---- the Recycle Bin ----------------------------------------------------------------
//
// Deleting goes through `IFileOperation`, the shell's own way of doing it,
// because it is the one way that says, item by item and before anything
// happens, whether a thing is about to be recycled or destroyed. Windows
// destroys what the Recycle Bin cannot hold — a file larger than the bin, or
// one on a drive that has none — and when it is not allowed to ask, it does not
// ask. So Sift listens (`IFileOperationProgressSink`), and an item that is not
// going to the bin stops the operation before it is touched.
//
// That is the second of two checks. What Windows says there is not always what
// it does, so what was asked for is measured against the bin first: see "how
// much the Recycle Bin holds", below.
//
// The tables are in the order the Windows SDK gives them (ShObjIdl_core.h).

/// `{947AAB5F-0A5C-4C13-B4D6-4BF7836FC9F8}`
const IID_IFILEOPERATION: GUID = GUID::from_u128(0x947aab5f_0a5c_4c13_b4d6_4bf7836fc9f8);
/// `{04B0F1A7-9490-44BC-96E1-4296A31252E2}`
const IID_IFILEOPERATIONPROGRESSSINK: GUID = GUID::from_u128(0x04b0f1a7_9490_44bc_96e1_4296a31252e2);
/// `{43826D1E-E718-42EE-BC55-A1E261C37BFE}`
const IID_ISHELLITEM: GUID = GUID::from_u128(0x43826d1e_e718_42ee_bc55_a1e261c37bfe);
/// `{00000000-0000-0000-C000-000000000046}`
const IID_IUNKNOWN: GUID = GUID::from_u128(0x00000000_0000_0000_c000_000000000046);

/// No windows of any kind, and deleting means the Recycle Bin. There is no
/// undo record: what Sift deletes is not put on Explorer's own Ctrl+Z.
const TRASH_FLAGS: u32 = FOF_NO_UI | FOFX_RECYCLEONDELETE;
/// Set in what a sink is told about an item that is going to the Recycle Bin.
const RECYCLE_IF_POSSIBLE: u32 = TSF_DELETE_RECYCLE_IF_POSSIBLE as u32;

#[repr(C)]
struct FileOperationTable {
    unknown: UnknownTable,
    advise: unsafe extern "system" fn(this: *mut c_void, sink: *mut c_void, cookie: *mut u32) -> HRESULT,
    unadvise: unsafe extern "system" fn(this: *mut c_void, cookie: u32) -> HRESULT,
    set_operation_flags: unsafe extern "system" fn(this: *mut c_void, flags: u32) -> HRESULT,
    set_progress_message: Unused,
    set_progress_dialog: Unused,
    set_properties: Unused,
    set_owner_window: Unused,
    apply_properties_to_item: Unused,
    apply_properties_to_items: Unused,
    rename_item: Unused,
    rename_items: Unused,
    move_item: Unused,
    move_items: Unused,
    copy_item: Unused,
    copy_items: Unused,
    delete_item: unsafe extern "system" fn(this: *mut c_void, item: *mut c_void, sink: *mut c_void) -> HRESULT,
    delete_items: Unused,
    new_item: Unused,
    perform_operations: unsafe extern "system" fn(this: *mut c_void) -> HRESULT,
    get_any_operations_aborted: Unused,
}

#[repr(C)]
struct ShellItemTable {
    unknown: UnknownTable,
    bind_to_handler: Unused,
    get_parent: Unused,
    get_display_name: unsafe extern "system" fn(this: *mut c_void, form: i32, name: *mut *mut u16) -> HRESULT,
    get_attributes: Unused,
    compare: Unused,
}

/// The table of the object Sift hands to the shell to be told what is
/// happening. Every entry is called by Windows, so every one is a function.
#[repr(C)]
struct SinkTable {
    query_interface: unsafe extern "system" fn(this: *mut c_void, iid: *const GUID, out: *mut *mut c_void) -> HRESULT,
    add_ref: unsafe extern "system" fn(this: *mut c_void) -> u32,
    release: unsafe extern "system" fn(this: *mut c_void) -> u32,
    start_operations: unsafe extern "system" fn(this: *mut c_void) -> HRESULT,
    finish_operations: unsafe extern "system" fn(this: *mut c_void, result: HRESULT) -> HRESULT,
    pre_rename_item: unsafe extern "system" fn(this: *mut c_void, flags: u32, item: *mut c_void, name: PCWSTR) -> HRESULT,
    post_rename_item: unsafe extern "system" fn(
        this: *mut c_void,
        flags: u32,
        item: *mut c_void,
        name: PCWSTR,
        result: HRESULT,
        made: *mut c_void,
    ) -> HRESULT,
    pre_move_item: unsafe extern "system" fn(
        this: *mut c_void,
        flags: u32,
        item: *mut c_void,
        folder: *mut c_void,
        name: PCWSTR,
    ) -> HRESULT,
    post_move_item: unsafe extern "system" fn(
        this: *mut c_void,
        flags: u32,
        item: *mut c_void,
        folder: *mut c_void,
        name: PCWSTR,
        result: HRESULT,
        made: *mut c_void,
    ) -> HRESULT,
    pre_copy_item: unsafe extern "system" fn(
        this: *mut c_void,
        flags: u32,
        item: *mut c_void,
        folder: *mut c_void,
        name: PCWSTR,
    ) -> HRESULT,
    post_copy_item: unsafe extern "system" fn(
        this: *mut c_void,
        flags: u32,
        item: *mut c_void,
        folder: *mut c_void,
        name: PCWSTR,
        result: HRESULT,
        made: *mut c_void,
    ) -> HRESULT,
    pre_delete_item: unsafe extern "system" fn(this: *mut c_void, flags: u32, item: *mut c_void) -> HRESULT,
    post_delete_item: unsafe extern "system" fn(
        this: *mut c_void,
        flags: u32,
        item: *mut c_void,
        result: HRESULT,
        in_bin: *mut c_void,
    ) -> HRESULT,
    pre_new_item: unsafe extern "system" fn(this: *mut c_void, flags: u32, folder: *mut c_void, name: PCWSTR) -> HRESULT,
    post_new_item: unsafe extern "system" fn(
        this: *mut c_void,
        flags: u32,
        folder: *mut c_void,
        name: PCWSTR,
        template: PCWSTR,
        attributes: u32,
        result: HRESULT,
        made: *mut c_void,
    ) -> HRESULT,
    update_progress: unsafe extern "system" fn(this: *mut c_void, total: u32, so_far: u32) -> HRESULT,
    reset_timer: unsafe extern "system" fn(this: *mut c_void) -> HRESULT,
    pause_timer: unsafe extern "system" fn(this: *mut c_void) -> HRESULT,
    resume_timer: unsafe extern "system" fn(this: *mut c_void) -> HRESULT,
}

/// What the shell said while it worked.
#[derive(Debug, Default)]
struct Heard {
    /// Deletes that succeeded and came with the item's new place in the bin.
    confirmed: usize,
    /// The first delete that succeeded and came with no such place.
    unconfirmed: Option<PathBuf>,
    /// The first item that was not going to the bin, which stopped everything.
    no_bin: Option<PathBuf>,
    /// The first delete that failed, and with what.
    failed: Option<(PathBuf, HRESULT)>,
    /// The items between being announced and being reported on, innermost last.
    in_hand: Vec<PathBuf>,
}

/// The object the shell reports to. It is a COM object in the plainest sense: a
/// pointer to it is a pointer to a pointer to its table, and it frees itself
/// when the last reference is given back.
#[repr(C)]
struct Sink {
    /// First, because that is what makes a `*mut Sink` an interface pointer.
    table: *const SinkTable,
    references: AtomicU32,
    heard: Mutex<Heard>,
}

static SINK_TABLE: SinkTable = SinkTable {
    query_interface: sink_query_interface,
    add_ref: sink_add_ref,
    release: sink_release,
    start_operations: sink_nothing,
    finish_operations: sink_finish_operations,
    pre_rename_item: sink_pre_rename_item,
    post_rename_item: sink_post_rename_item,
    pre_move_item: sink_pre_transfer_item,
    post_move_item: sink_post_transfer_item,
    pre_copy_item: sink_pre_transfer_item,
    post_copy_item: sink_post_transfer_item,
    pre_delete_item: sink_pre_delete_item,
    post_delete_item: sink_post_delete_item,
    pre_new_item: sink_pre_rename_item,
    post_new_item: sink_post_new_item,
    update_progress: sink_update_progress,
    reset_timer: sink_nothing,
    pause_timer: sink_nothing,
    resume_timer: sink_nothing,
};

fn same_guid(a: &GUID, b: &GUID) -> bool {
    a.data1 == b.data1 && a.data2 == b.data2 && a.data3 == b.data3 && a.data4 == b.data4
}

/// The sink behind an interface pointer the shell passed back.
///
/// # Safety
/// `this` must be a pointer handed out by [`OwnSink::new`] for an object that
/// still has a reference, which is what COM promises of every call it makes.
unsafe fn sink<'a>(this: *mut c_void) -> &'a Sink {
    // SAFETY: by the caller's promise `this` is a live `Sink`. Everything in it
    // that changes is an atomic or behind a lock, so a shared borrow is enough.
    unsafe { &*this.cast::<Sink>() }
}

impl Sink {
    fn heard(&self) -> MutexGuard<'_, Heard> {
        // A lock poisoned by a panic elsewhere still guards plain data, and
        // nothing here may panic: these functions are called by Windows.
        self.heard.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

unsafe extern "system" fn sink_query_interface(this: *mut c_void, iid: *const GUID, out: *mut *mut c_void) -> HRESULT {
    if out.is_null() {
        return E_POINTER;
    }
    // SAFETY: `iid` is null or points at an identifier for the length of the
    // call, as COM requires of whoever is calling.
    let wanted = unsafe { iid.as_ref() };
    let ours = wanted.is_some_and(|w| same_guid(w, &IID_IUNKNOWN) || same_guid(w, &IID_IFILEOPERATIONPROGRESSSINK));
    // SAFETY: `out` is not null and is the caller's place for the answer. The
    // new reference is counted before the pointer is handed out.
    unsafe {
        if ours {
            sink_add_ref(this);
            *out = this;
            S_OK
        } else {
            *out = ptr::null_mut();
            E_NOINTERFACE
        }
    }
}

unsafe extern "system" fn sink_add_ref(this: *mut c_void) -> u32 {
    // SAFETY: see `sink`.
    unsafe { sink(this) }.references.fetch_add(1, Ordering::Relaxed) + 1
}

unsafe extern "system" fn sink_release(this: *mut c_void) -> u32 {
    // SAFETY: see `sink`. The borrow ends before the object can be freed.
    let left = unsafe { sink(this) }.references.fetch_sub(1, Ordering::AcqRel).wrapping_sub(1);
    if left == 0 {
        // SAFETY: that was the last reference, so nothing else can reach the
        // object. It was made by `Box::into_raw` in `OwnSink::new` and is
        // freed exactly once, here.
        drop(unsafe { Box::from_raw(this.cast::<Sink>()) });
    }
    left
}

/// The file-system path of a shell item, or an empty path if it will not say.
///
/// # Safety
/// `item` must be null or a live `IShellItem`.
unsafe fn item_path(item: *mut c_void) -> PathBuf {
    if item.is_null() {
        return PathBuf::new();
    }
    let mut raw: *mut u16 = ptr::null_mut();
    // SAFETY: `item` is a live `IShellItem` by the caller's promise, so it
    // points at a pointer to that interface's table; `raw` is a valid place
    // for the result, which becomes ours to free.
    unsafe {
        let table: &ShellItemTable = &**item.cast::<*const ShellItemTable>();
        let hr = (table.get_display_name)(item, SIGDN_FILESYSPATH, &mut raw);
        take_shell_path(hr >= 0, raw).unwrap_or_default()
    }
}

unsafe extern "system" fn sink_pre_delete_item(this: *mut c_void, flags: u32, item: *mut c_void) -> HRESULT {
    // SAFETY: see `sink`; `item` is the live item the shell is about to act on.
    let (sink, path) = unsafe { (sink(this), item_path(item)) };
    let mut heard = sink.heard();
    if heard.no_bin.is_some() {
        return E_ABORT;
    }
    if flags & RECYCLE_IF_POSSIBLE == 0 {
        // Windows is about to destroy this one. A failure here cancels it and
        // everything queued after it, before any of them is touched.
        heard.no_bin = Some(path);
        return E_ABORT;
    }
    heard.in_hand.push(path);
    S_OK
}

unsafe extern "system" fn sink_post_delete_item(
    this: *mut c_void,
    _flags: u32,
    item: *mut c_void,
    result: HRESULT,
    in_bin: *mut c_void,
) -> HRESULT {
    // SAFETY: see `sink`.
    let sink = unsafe { sink(this) };
    let announced = {
        let mut heard = sink.heard();
        if heard.no_bin.is_some() {
            // Stopped already; whatever is reported now is the stopping.
            return S_OK;
        }
        heard.in_hand.pop()
    };
    // Its name was taken when it was announced, while it was certainly there.
    // The lock is not held while the shell is asked anything.
    let path = match announced {
        Some(path) => path,
        // SAFETY: `item` is the item the shell is reporting on.
        None => unsafe { item_path(item) },
    };
    let mut heard = sink.heard();
    if result < 0 {
        heard.failed.get_or_insert((path, result));
    } else if in_bin.is_null() {
        heard.unconfirmed.get_or_insert(path);
    } else {
        heard.confirmed += 1;
    }
    S_OK
}

unsafe extern "system" fn sink_nothing(_this: *mut c_void) -> HRESULT {
    S_OK
}

unsafe extern "system" fn sink_finish_operations(_this: *mut c_void, _result: HRESULT) -> HRESULT {
    S_OK
}

unsafe extern "system" fn sink_update_progress(_this: *mut c_void, _total: u32, _so_far: u32) -> HRESULT {
    S_OK
}

// Nothing but deleting is ever asked for, so the entries below are not
// expected to be reached. They are there because the table has to be whole.

unsafe extern "system" fn sink_pre_rename_item(
    _this: *mut c_void,
    _flags: u32,
    _item: *mut c_void,
    _name: PCWSTR,
) -> HRESULT {
    S_OK
}

unsafe extern "system" fn sink_post_rename_item(
    _this: *mut c_void,
    _flags: u32,
    _item: *mut c_void,
    _name: PCWSTR,
    _result: HRESULT,
    _made: *mut c_void,
) -> HRESULT {
    S_OK
}

unsafe extern "system" fn sink_pre_transfer_item(
    _this: *mut c_void,
    _flags: u32,
    _item: *mut c_void,
    _folder: *mut c_void,
    _name: PCWSTR,
) -> HRESULT {
    S_OK
}

unsafe extern "system" fn sink_post_transfer_item(
    _this: *mut c_void,
    _flags: u32,
    _item: *mut c_void,
    _folder: *mut c_void,
    _name: PCWSTR,
    _result: HRESULT,
    _made: *mut c_void,
) -> HRESULT {
    S_OK
}

// Eight arguments because that is how many the interface gives it.
#[allow(clippy::too_many_arguments)]
unsafe extern "system" fn sink_post_new_item(
    _this: *mut c_void,
    _flags: u32,
    _folder: *mut c_void,
    _name: PCWSTR,
    _template: PCWSTR,
    _attributes: u32,
    _result: HRESULT,
    _made: *mut c_void,
) -> HRESULT {
    S_OK
}

/// Sift's own reference to a sink, given back when this is dropped.
struct OwnSink(*mut Sink);

impl OwnSink {
    fn new() -> OwnSink {
        let sink = Sink { table: &SINK_TABLE, references: AtomicU32::new(1), heard: Mutex::new(Heard::default()) };
        OwnSink(Box::into_raw(Box::new(sink)))
    }

    /// The pointer the shell is given.
    fn as_interface(&self) -> *mut c_void {
        self.0.cast::<c_void>()
    }

    /// Everything heard so far, taken.
    fn heard(&self) -> Heard {
        // SAFETY: this value holds a reference, so the object is alive.
        std::mem::take(&mut *unsafe { sink(self.as_interface()) }.heard())
    }
}

impl Drop for OwnSink {
    fn drop(&mut self) {
        // SAFETY: gives back the one reference this value has held since `new`.
        unsafe { sink_release(self.as_interface()) };
    }
}

/// `path` as the shell is given it, or `None` if Windows would not take it as
/// it is written: not a full path on a drive or a share, or with a name in it
/// that Windows would take for another.
fn recyclable(path: &Path) -> Option<Vec<u16>> {
    let mut parts = path.components();
    match parts.next()? {
        Component::Prefix(prefix) if matches!(prefix.kind(), Prefix::Disk(_) | Prefix::UNC(..)) => {}
        _ => return None,
    }
    if parts.next() != Some(Component::RootDir) {
        return None;
    }
    let mut names = 0;
    for part in parts {
        match part {
            Component::Normal(name) if !misread_by_windows(&name.to_string_lossy()) => names += 1,
            _ => return None,
        }
    }
    // A drive is not something to delete.
    if names == 0 {
        return None;
    }
    wide(path.as_os_str())
}

fn trash_code(hr: HRESULT) -> TrashError {
    TrashError::Os { code: hr }
}

/// Whether nothing is at `path` any more.
fn is_gone(path: &Path) -> bool {
    matches!(std::fs::symlink_metadata(path), Err(e) if e.kind() == io::ErrorKind::NotFound)
}

/// What to tell the application, from what the shell said and what the disk
/// shows. `performed` is what `PerformOperations` returned.
fn account(paths: &[PathBuf], heard: Heard, performed: HRESULT) -> Trashed {
    let gone = paths.iter().filter(|p| is_gone(p)).count();
    let still_there = || paths.iter().find(|p| !is_gone(p)).cloned().unwrap_or_default();
    let named = |path: PathBuf| if path.as_os_str().is_empty() { still_there() } else { path };
    let stopped_by = if let Some(path) = heard.no_bin {
        Some(TrashError::NoBin { path: named(path) })
    } else if let Some((path, code)) = heard.failed {
        Some(TrashError::Item { path: named(path), code })
    } else if heard.confirmed < gone {
        // Something went, and the shell did not say where to.
        let path = heard.unconfirmed.filter(|p| !p.as_os_str().is_empty());
        Some(TrashError::Unconfirmed { path: path.or_else(|| paths.iter().find(|p| is_gone(p)).cloned()).unwrap_or_default() })
    } else if gone < paths.len() {
        // Something is still there, and nothing was said about it.
        Some(TrashError::Item { path: still_there(), code: performed })
    } else {
        None
    };
    Trashed { recycled: gone.min(heard.confirmed), stopped_by }
}

// ---- how much the Recycle Bin holds -------------------------------------------------
//
// Before each item Windows says whether it is going to the Recycle Bin, and the
// listener above stops the ones that are not. In one case what Windows says is
// not what it does: something larger than the bin is allowed to be is announced
// as going to the bin, and then destroyed. That was seen on a real machine, not
// read anywhere: with the bin of a drive set to 1 MB, a file of 3 MB was
// announced as recyclable and was gone for good (CI run 46812608093). Explorer
// asks before it does that. A program that has switched the questions off, as
// this one has, is not asked.
//
// So that case is settled here, before Windows is handed anything. What was
// asked for is measured, and it goes ahead only if all of it fits in the bin of
// its drive, at the size Windows has recorded for that bin and this user. Where
// no size can be read — a network place, a drive whose bin Windows has not set
// up — nothing goes ahead either.
//
// Whether a bin is switched off is deliberately not looked up here. That one
// Windows does say truthfully, and the listener has been seen to stop it.

/// Under the current user's key: the Recycle Bin's settings, one key a drive.
const BIN_SETTINGS: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\BitBucket\Volume";
/// In such a key: the size the drive's bin may grow to, in megabytes.
const BIN_SIZE: &str = "MaxCapacity";
/// What files are counted in when a drive will not say what it keeps them in.
const USUAL_CLUSTER: u64 = 4096;

/// Whether `path` is written as a network place.
fn on_a_network_place(path: &Path) -> bool {
    matches!(path.components().next(), Some(Component::Prefix(prefix)) if matches!(prefix.kind(), Prefix::UNC(..)))
}

/// Where the drive that holds `path` is mounted, NUL-terminated and ending in
/// a backslash: `C:\`, or the folder another drive is mounted in.
fn mounted_at(path: &Path) -> Option<Vec<u16>> {
    let wide = wide_at_any_length(path).ok()?;
    // The answer is the front of a full path, so it is never the longer.
    let mut root = vec![0u16; wide.len().max(260) + 1];
    let room = u32::try_from(root.len()).ok()?;
    // SAFETY: `wide` is NUL-terminated and outlives the call; `root` is
    // writable for `room` units, which is its whole length.
    if unsafe { GetVolumePathNameW(wide.as_ptr(), root.as_mut_ptr(), room) } == 0 {
        return None;
    }
    let len = root.iter().position(|&unit| unit == 0)?;
    root.truncate(len + 1);
    Some(root)
}

/// The name Windows files a drive's settings under: the part in braces of
/// `\\?\Volume{…}\`. `None` for what is not a drive of this computer, such as
/// a network place that has been given a drive letter.
fn volume_id(root: &[u16]) -> Option<String> {
    let mut name = [0u16; 64];
    // SAFETY: `root` is NUL-terminated and ends in a backslash, as the call
    // requires; `name` is writable for the 64 units it is said to have.
    if unsafe { GetVolumeNameForVolumeMountPointW(root.as_ptr(), name.as_mut_ptr(), 64) } == 0 {
        return None;
    }
    let len = name.iter().position(|&unit| unit == 0)?;
    let text = String::from_utf16(&name[..len]).ok()?;
    let from = text.find('{')?;
    let to = from + text[from..].find('}')?;
    Some(text[from..=to].to_string())
}

/// How much the Recycle Bin of the drive mounted at `root` may hold, in bytes,
/// as Windows has it recorded for this user under the drive's name, `id`.
fn bin_room(root: &[u16], id: &str) -> Option<u64> {
    let key = format!(r"{BIN_SETTINGS}\{id}");
    let megabytes = registry_read_number(&key, BIN_SIZE).or_else(|| {
        // Nothing is recorded. Asking Windows about the bin may make it set
        // the bin up and write its settings down. Whether it did is found by
        // reading again, and if it did not there is still no size to go by.
        let mut info = SHQUERYRBINFO { cbSize: size_of::<SHQUERYRBINFO>() as u32, i64Size: 0, i64NumItems: 0 };
        // SAFETY: `root` is NUL-terminated and outlives the call, and `info`
        // is a valid structure with its size set, as the call requires.
        unsafe { SHQueryRecycleBinW(root.as_ptr(), &mut info) };
        registry_read_number(&key, BIN_SIZE)
    })?;
    Some(u64::from(megabytes) * 1024 * 1024)
}

/// The unit the drive mounted at `root` keeps files in.
fn cluster_of(root: &[u16]) -> u64 {
    let (mut sectors, mut bytes, mut free, mut all) = (0u32, 0u32, 0u32, 0u32);
    // SAFETY: `root` is NUL-terminated and outlives the call, and the four
    // numbers are valid places for its answers.
    let ok = unsafe { GetDiskFreeSpaceW(root.as_ptr(), &mut sectors, &mut bytes, &mut free, &mut all) };
    match u64::from(sectors) * u64::from(bytes) {
        cluster if ok != 0 && cluster > 0 => cluster,
        _ => USUAL_CLUSTER,
    }
}

/// What `path` takes up, with everything under it: each file in whole
/// clusters, and a cluster for each folder. That is never less than Windows
/// counts, whichever way it counts. Links are not followed: a link goes to
/// the bin as a link, and what it points at stays where it is.
fn weight(path: &Path, cluster: u64) -> io::Result<u64> {
    let cluster = cluster.max(1);
    let whole = |bytes: u64| bytes.div_ceil(cluster).saturating_mul(cluster);
    let meta = std::fs::symlink_metadata(path)?;
    if !meta.is_dir() {
        return Ok(whole(meta.len()));
    }
    let mut total = cluster;
    let mut folders = vec![path.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(&folder)? {
            let entry = entry?;
            let meta = entry.metadata()?;
            if meta.is_dir() {
                total = total.saturating_add(cluster);
                folders.push(entry.path());
            } else {
                total = total.saturating_add(whole(meta.len()));
            }
        }
    }
    Ok(total)
}

/// Whether what was asked for on one drive fits in its bin: `weight` in all,
/// in `items` things, of which `largest` is the largest.
///
/// It is all of it together that must fit. A bin that is full is understood
/// to make room for a newcomer by dropping what it has held longest, and that
/// must not be something from the same request. And as large as the bin is too
/// large: the comparison Windows makes is not known to the byte, so the doubt
/// goes to keeping the file.
fn fits(room: u64, weight: u64, items: usize, largest: (&Path, u64)) -> Result<(), TrashError> {
    if largest.1 >= room {
        Err(TrashError::TooLarge { path: largest.0.to_path_buf(), items: 1 })
    } else if weight >= room {
        Err(TrashError::TooLarge { path: largest.0.to_path_buf(), items })
    } else {
        Ok(())
    }
}

/// A failure of the standard library, as the code the shell would have given.
fn hresult_of(e: &io::Error) -> HRESULT {
    match e.raw_os_error().and_then(|code| u32::try_from(code).ok()) {
        // The wrapping the shell gives a Win32 code.
        Some(code) if code != 0 => i32::from_ne_bytes((0x8007_0000 | (code & 0xFFFF)).to_ne_bytes()),
        _ => E_FAIL,
    }
}

/// One drive's bin, and what has been asked of it.
struct Asked {
    id: String,
    room: u64,
    cluster: u64,
    items: usize,
    weight: u64,
    largest: (PathBuf, u64),
}

/// Refuse what does not fit the Recycle Bin of its drive, before Windows is
/// handed anything. See the note at the head of this section.
fn fits_the_bin(paths: &[PathBuf]) -> Result<(), TrashError> {
    // Where each one is comes first, because it is quick: a place with no bin
    // to measure against is refused before anything is measured.
    let mut drives: Vec<Asked> = Vec::new();
    let mut placed: Vec<(&PathBuf, usize)> = Vec::new();
    for path in paths {
        // Not there, so there is nothing to destroy. Windows will say that it
        // is missing, which is the better answer.
        if is_gone(path) {
            continue;
        }
        let no_bin = || TrashError::NoBin { path: path.clone() };
        if on_a_network_place(path) {
            return Err(no_bin());
        }
        let root = mounted_at(path).ok_or_else(no_bin)?;
        let id = volume_id(&root).ok_or_else(no_bin)?;
        let at = match drives.iter().position(|drive| drive.id == id) {
            Some(at) => at,
            None => {
                let room = bin_room(&root, &id).ok_or_else(no_bin)?;
                let cluster = cluster_of(&root);
                drives.push(Asked { id, room, cluster, items: 0, weight: 0, largest: (PathBuf::new(), 0) });
                drives.len() - 1
            }
        };
        placed.push((path, at));
    }
    for (path, at) in placed {
        let drive = &mut drives[at];
        let takes = match weight(path, drive.cluster) {
            Ok(takes) => takes,
            // It went while the others were being looked at.
            Err(e) if e.kind() == io::ErrorKind::NotFound && is_gone(path) => continue,
            // What cannot be measured cannot be shown to fit.
            Err(e) => return Err(TrashError::Item { path: path.clone(), code: hresult_of(&e) }),
        };
        drive.items += 1;
        drive.weight = drive.weight.saturating_add(takes);
        if drive.items == 1 || takes > drive.largest.1 {
            drive.largest = (path.clone(), takes);
        }
    }
    drives
        .iter()
        .filter(|drive| drive.items > 0)
        .try_for_each(|drive| fits(drive.room, drive.weight, drive.items, (&drive.largest.0, drive.largest.1)))
}

pub fn trash(paths: &[PathBuf]) -> Result<Trashed, TrashError> {
    if paths.is_empty() {
        return Ok(Trashed::default());
    }
    // Every path is looked at before any of them is handed over.
    let mut wides = Vec::with_capacity(paths.len());
    for path in paths {
        wides.push(recyclable(path).ok_or_else(|| TrashError::UnsafePath { path: path.clone() })?);
    }

    // Declared before anything that uses COM, so that it is dropped after it.
    let _com = Apartment::enter();
    // And all of it must fit the bin, which Windows cannot be relied on to say.
    fits_the_bin(paths)?;
    hand_over(paths, &wides)
}

/// Hand `paths` to the shell to be recycled, with the listener attached.
/// `wides` are the same paths as [`recyclable`] gave them. COM must have been
/// entered on this thread, and what is asked for must have passed
/// [`fits_the_bin`]: this does not look again.
fn hand_over(paths: &[PathBuf], wides: &[Vec<u16>]) -> Result<Trashed, TrashError> {
    let mut raw: *mut c_void = ptr::null_mut();
    // SAFETY: both identifiers are valid for the call; a null outer object
    // means no aggregation; `raw` is a valid place for the result.
    let hr = unsafe { CoCreateInstance(&FileOperation, ptr::null_mut(), CLSCTX_ALL, &IID_IFILEOPERATION, &mut raw) };
    if hr < 0 || raw.is_null() {
        return Err(trash_code(hr));
    }
    let operation = ComObject(raw);
    // SAFETY: the object was created for IID_IFILEOPERATION.
    let table: &FileOperationTable = unsafe { operation.table() };

    // SAFETY: `operation` is alive; the argument is a plain number.
    let hr = unsafe { (table.set_operation_flags)(operation.0, TRASH_FLAGS) };
    if hr < 0 {
        return Err(trash_code(hr));
    }

    // Without the listener there is no knowing what Windows is about to do, so
    // if it cannot be attached nothing is performed.
    let listener = OwnSink::new();
    let mut cookie = 0u32;
    // SAFETY: `operation` is alive; `listener` is a live object whose table is
    // that of IFileOperationProgressSink, and the shell takes its own
    // reference to it; `cookie` is a valid place for the result.
    let hr = unsafe { (table.advise)(operation.0, listener.as_interface(), &mut cookie) };
    if hr < 0 {
        return Err(trash_code(hr));
    }

    let mut queued: HRESULT = S_OK;
    let mut refused: Option<&PathBuf> = None;
    for (path, wide) in paths.iter().zip(wides) {
        let mut raw: *mut c_void = ptr::null_mut();
        // SAFETY: `wide` is NUL-terminated and outlives the call; a null bind
        // context is permitted; the identifier is valid and `raw` is a valid
        // place for the result.
        queued = unsafe { SHCreateItemFromParsingName(wide.as_ptr(), ptr::null_mut(), &IID_ISHELLITEM, &mut raw) };
        if queued >= 0 && raw.is_null() {
            queued = E_POINTER;
        }
        if queued >= 0 {
            let item = ComObject(raw);
            // SAFETY: both objects are alive, and a null sink for this one
            // item is permitted. The operation takes its own reference to the
            // item, so ours can go when `item` is dropped.
            queued = unsafe { (table.delete_item)(operation.0, item.0, ptr::null_mut()) };
        }
        if queued < 0 {
            refused = Some(path);
            break;
        }
    }

    let result = match refused {
        // One of them could not even be queued. Nothing has been performed,
        // and nothing will be: it is all of them or none.
        Some(path) => Trashed { recycled: 0, stopped_by: Some(TrashError::Item { path: path.clone(), code: queued }) },
        None => {
            // SAFETY: `operation` is alive. This is the call that does the work.
            let performed = unsafe { (table.perform_operations)(operation.0) };
            account(paths, listener.heard(), performed)
        }
    };
    // SAFETY: `operation` is alive and `cookie` is what `advise` returned. This
    // is what makes the shell give back its reference to the listener.
    unsafe { (table.unadvise)(operation.0, cookie) };
    Ok(result)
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
        for verb in [ShellVerb::Open, ShellVerb::Reveal, ShellVerb::OpenWith, ShellVerb::Properties] {
            assert_eq!(shell(verb, Path::new("C:\\a\0b")), Err(ShellError::InvalidPath), "{verb:?}");
        }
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
        // One pointer per method: IUnknown has 3, and every interface's
        // table begins with them. A table that is the wrong size has an
        // entry missing or doubled, and every call after it lands on the
        // wrong function. The tables of the interfaces themselves are
        // measured where they are declared, with the operations.
        let pointer = size_of::<usize>();
        assert_eq!(size_of::<UnknownTable>(), 3 * pointer);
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

    // ---- file operations -----------------------------------------------------------

    use std::fs;
    use std::sync::atomic::AtomicUsize;

    /// A scratch folder that removes itself.
    struct Scratch(PathBuf);

    impl Scratch {
        fn in_folder(parent: &Path, tag: &str) -> Scratch {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let n = NEXT.fetch_add(1, Ordering::SeqCst);
            let dir = parent.join(format!("sift-win32-{tag}-{}-{n}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).expect("create scratch folder");
            Scratch(dir)
        }

        fn new(tag: &str) -> Scratch {
            Scratch::in_folder(&std::env::temp_dir(), tag)
        }

        fn at(&self, rel: &str) -> PathBuf {
            self.0.join(rel)
        }

        fn file(&self, rel: &str, bytes: &[u8]) -> PathBuf {
            let path = self.at(rel);
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).expect("create parent");
            }
            fs::write(&path, bytes).expect("write file");
            path
        }

        fn names(&self) -> Vec<String> {
            let mut names: Vec<String> = fs::read_dir(&self.0)
                .expect("list scratch folder")
                .flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect();
            names.sort();
            names
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// Whether this is a build machine, where a test that cannot run must say
    /// so by failing: a test that quietly does nothing proves nothing, and
    /// there is nobody watching the output to notice.
    fn must_run() -> bool {
        std::env::var_os("CI").is_some()
    }

    fn hresult(bits: u32) -> HRESULT {
        i32::from_ne_bytes(bits.to_ne_bytes())
    }

    /// How many items the Recycle Bin of the drive `path` is on holds.
    fn recycle_bin_items(path: &Path) -> Option<i64> {
        let Some(Component::Prefix(prefix)) = path.components().next() else { return None };
        let mut root = prefix.as_os_str().to_os_string();
        root.push("\\");
        let root = wide(&root)?;
        let mut info = SHQUERYRBINFO { cbSize: size_of::<SHQUERYRBINFO>() as u32, i64Size: 0, i64NumItems: 0 };
        // SAFETY: `root` is NUL-terminated and outlives the call, and `info`
        // is a valid structure with its size set, as the call requires.
        let hr = unsafe { SHQueryRecycleBinW(root.as_ptr(), &mut info) };
        (hr >= 0).then_some(info.i64NumItems)
    }

    #[test]
    fn the_tables_for_deleting_are_the_size_their_interfaces_are() {
        use std::mem::offset_of;
        let pointer = size_of::<usize>();
        // IFileOperation: IUnknown's 3 and 20 of its own.
        assert_eq!(size_of::<FileOperationTable>(), 23 * pointer);
        assert_eq!(offset_of!(FileOperationTable, advise), 3 * pointer);
        assert_eq!(offset_of!(FileOperationTable, unadvise), 4 * pointer);
        assert_eq!(offset_of!(FileOperationTable, set_operation_flags), 5 * pointer);
        assert_eq!(offset_of!(FileOperationTable, delete_item), 18 * pointer);
        assert_eq!(offset_of!(FileOperationTable, perform_operations), 21 * pointer);
        // IShellItem: 3 and 5.
        assert_eq!(size_of::<ShellItemTable>(), 8 * pointer);
        assert_eq!(offset_of!(ShellItemTable, get_display_name), 5 * pointer);
        // IFileOperationProgressSink: 3 and 16.
        assert_eq!(size_of::<SinkTable>(), 19 * pointer);
        assert_eq!(offset_of!(SinkTable, pre_delete_item), 11 * pointer);
        assert_eq!(offset_of!(SinkTable, post_delete_item), 12 * pointer);
        assert_eq!(offset_of!(SinkTable, update_progress), 15 * pointer);
        // A pointer to the object has to be a pointer to its table's pointer.
        assert_eq!(offset_of!(Sink, table), 0);
    }

    #[test]
    fn the_listener_is_counted_like_any_com_object() {
        let own = OwnSink::new();
        let this = own.as_interface();
        let mut out: *mut c_void = ptr::null_mut();
        // SAFETY: `this` is a live sink for the whole block, because `own`
        // holds a reference throughout; every reference taken is given back.
        unsafe {
            assert_eq!(sink_query_interface(this, &IID_IFILEOPERATIONPROGRESSSINK, &mut out), S_OK);
            assert_eq!(out, this, "one object, one pointer");
            assert_eq!(sink_add_ref(this), 3);
            assert_eq!(sink_release(this), 2);
            assert_eq!(sink_release(this), 1, "the reference the query handed out");

            out = ptr::null_mut();
            assert_eq!(sink_query_interface(this, &IID_IUNKNOWN, &mut out), S_OK);
            assert_eq!(out, this);
            assert_eq!(sink_release(this), 1);

            // Asked for something it is not, it says so and hands out nothing.
            out = this;
            assert_eq!(sink_query_interface(this, &IID_ISHELLITEM, &mut out), E_NOINTERFACE);
            assert!(out.is_null());
            assert_eq!(sink_query_interface(this, ptr::null(), &mut out), E_NOINTERFACE);
            assert_eq!(sink_query_interface(this, &IID_IUNKNOWN, ptr::null_mut()), E_POINTER);
            assert_eq!(sink_add_ref(this), 2, "none of which counted a reference");
            assert_eq!(sink_release(this), 1);

            // The shell may outlive our interest in it: the object stays until
            // the last reference goes, whoever holds it.
            sink_add_ref(this);
        }
        drop(own);
        // SAFETY: the reference taken just above keeps the object alive until
        // this call, which gives it back and frees it.
        assert_eq!(unsafe { sink_release(this) }, 0);
    }

    #[test]
    fn the_listener_stops_what_is_not_going_to_the_bin() {
        let own = OwnSink::new();
        let this = own.as_interface();
        let no_item: *mut c_void = ptr::null_mut();
        // Only ever compared with null, never followed.
        let somewhere_in_the_bin = ptr::NonNull::<c_void>::dangling().as_ptr();
        let in_use = hresult(0x8007_0020);
        // SAFETY: `this` is a live sink, kept so by `own`. A null item is
        // allowed for; the other pointer is only tested for being null.
        unsafe {
            // Announced as going to the bin, and reported as being there.
            assert_eq!(sink_pre_delete_item(this, RECYCLE_IF_POSSIBLE | 0x20, no_item), S_OK);
            assert_eq!(sink_post_delete_item(this, 0, no_item, S_OK, somewhere_in_the_bin), S_OK);
            // Reported as deleted, with nowhere in the bin to show for it.
            assert_eq!(sink_pre_delete_item(this, RECYCLE_IF_POSSIBLE, no_item), S_OK);
            assert_eq!(sink_post_delete_item(this, 0, no_item, S_OK, ptr::null_mut()), S_OK);
            // Failed.
            assert_eq!(sink_pre_delete_item(this, RECYCLE_IF_POSSIBLE, no_item), S_OK);
            assert_eq!(sink_post_delete_item(this, 0, no_item, in_use, ptr::null_mut()), S_OK);
            // The rest of the table answers and does nothing.
            assert_eq!(sink_nothing(this), S_OK);
            assert_eq!(sink_finish_operations(this, S_OK), S_OK);
            assert_eq!(sink_update_progress(this, 10, 3), S_OK);
        }
        let heard = own.heard();
        assert_eq!(heard.confirmed, 1);
        assert_eq!(heard.unconfirmed, Some(PathBuf::new()));
        assert_eq!(heard.failed, Some((PathBuf::new(), in_use)));
        assert_eq!(heard.no_bin, None);
        assert!(heard.in_hand.is_empty(), "every item announced was reported on");

        // SAFETY: as above.
        unsafe {
            // Every flag but the one that matters: this one is about to be
            // destroyed, so it is refused, and so is everything after it.
            assert_eq!(sink_pre_delete_item(this, !RECYCLE_IF_POSSIBLE, no_item), E_ABORT);
            assert_eq!(sink_pre_delete_item(this, RECYCLE_IF_POSSIBLE, no_item), E_ABORT);
            assert_eq!(sink_post_delete_item(this, 0, no_item, E_ABORT, ptr::null_mut()), S_OK);
            assert_eq!(sink_post_delete_item(this, 0, no_item, S_OK, somewhere_in_the_bin), S_OK);
        }
        let heard = own.heard();
        assert_eq!(heard.no_bin, Some(PathBuf::new()));
        assert_eq!((heard.confirmed, heard.failed, heard.unconfirmed), (0, None, None), "nothing after the stop counts");
    }

    #[test]
    fn the_account_is_what_the_disk_shows_and_what_windows_said() {
        let s = Scratch::new("account");
        let here = s.file("still-here.txt", b"x");
        let (gone, also_gone) = (s.at("gone.txt"), s.at("also-gone.txt"));
        let heard = |confirmed| Heard { confirmed, ..Heard::default() };
        let denied = hresult(0x8007_0005);

        // Gone, and Windows said where to.
        assert_eq!(
            account(&[gone.clone(), also_gone.clone()], heard(2), S_OK),
            Trashed { recycled: 2, stopped_by: None }
        );
        // What Windows says about the things inside a folder adds nothing.
        assert_eq!(account(std::slice::from_ref(&gone), heard(5), S_OK), Trashed { recycled: 1, stopped_by: None });

        // Gone, and Windows did not say where to: never counted as recycled.
        assert_eq!(
            account(std::slice::from_ref(&gone), heard(0), S_OK),
            Trashed { recycled: 0, stopped_by: Some(TrashError::Unconfirmed { path: gone.clone() }) }
        );
        let named = Heard { confirmed: 1, unconfirmed: Some(also_gone.clone()), ..Heard::default() };
        assert_eq!(
            account(&[gone.clone(), also_gone.clone()], named, S_OK),
            Trashed { recycled: 1, stopped_by: Some(TrashError::Unconfirmed { path: also_gone.clone() }) }
        );

        // Still there, and nothing said about it.
        assert_eq!(
            account(std::slice::from_ref(&here), heard(0), S_OK),
            Trashed { recycled: 0, stopped_by: Some(TrashError::Item { path: here.clone(), code: 0 }) }
        );
        assert_eq!(
            account(&[gone.clone(), here.clone()], heard(1), denied),
            Trashed { recycled: 1, stopped_by: Some(TrashError::Item { path: here.clone(), code: denied }) }
        );

        // Stopped because it would have been destroyed. If the shell did not
        // give the name, the one that is still there is named.
        let stopped = Heard { no_bin: Some(PathBuf::new()), ..Heard::default() };
        assert_eq!(
            account(std::slice::from_ref(&here), stopped, hresult(0x8027_0000)),
            Trashed { recycled: 0, stopped_by: Some(TrashError::NoBin { path: here.clone() }) }
        );
        let stopped = Heard { confirmed: 1, no_bin: Some(PathBuf::from(r"\\server\share\big.iso")), ..Heard::default() };
        assert_eq!(
            account(&[gone.clone(), here.clone()], stopped, hresult(0x8027_0000)),
            Trashed {
                recycled: 1,
                stopped_by: Some(TrashError::NoBin { path: PathBuf::from(r"\\server\share\big.iso") })
            }
        );

        // One that failed, with the code it failed with.
        let failed = Heard { confirmed: 1, failed: Some((here.clone(), denied)), ..Heard::default() };
        assert_eq!(
            account(&[gone, here.clone()], failed, S_OK),
            Trashed { recycled: 1, stopped_by: Some(TrashError::Item { path: here, code: denied }) }
        );
    }

    #[test]
    fn only_a_full_path_made_of_ordinary_names_is_handed_to_the_bin() {
        for fine in [r"C:\a\b.txt", r"c:\a b\c", r"C:\a\b\", r"\\server\share\a", r"C:\a\.hidden", r"C:\a\b.tar.gz"] {
            assert!(recyclable(Path::new(fine)).is_some(), "{fine}");
        }
        let refused = [
            r"a\b",                  // not a full path
            r"b.txt",
            r"\a\b",                 // no drive
            r"C:a",                  // a drive, but relative to wherever it is
            r"C:\",                  // a drive is not something to delete
            r"\\server\share\",      // nor is a share
            r"\\?\C:\a\b",           // the long form, taken as written by some calls and not others
            r"\\.\C:\a",             // a device
            r"C:\a\..\b",            // means something only once resolved
            r"C:\a\report.",         // Windows would read `report`
            r"C:\a\report ",
            r"C:\a.\b",              // and here it would look in `a`
            r"C:\a\NUL",
            r"C:\a\nul.txt",
            "C:\\a\0\\b",            // would be cut short at the NUL
            "",
        ];
        for path in refused {
            assert!(recyclable(Path::new(path)).is_none(), "{path:?}");
            // And asking for it does nothing but say so.
            assert_eq!(
                trash(&[PathBuf::from(path)]),
                Err(TrashError::UnsafePath { path: PathBuf::from(path) }),
                "{path:?}"
            );
        }
        assert_eq!(trash(&[]), Ok(Trashed::default()), "nothing asked, nothing done");
    }

    #[test]
    fn one_path_that_cannot_be_trusted_keeps_all_of_them_out_of_the_bin() {
        let s = Scratch::new("all-or-none");
        let fine = s.file("fine.txt", b"x");
        let out = trash(&[fine.clone(), PathBuf::from(r"relative\name.txt")]);
        assert_eq!(out, Err(TrashError::UnsafePath { path: PathBuf::from(r"relative\name.txt") }));
        assert!(fine.is_file(), "the one before it was not touched");
    }

    #[test]
    fn the_long_form_of_a_path_means_what_the_short_form_did() {
        let long = |p: &str| long_form(Path::new(p)).map(|p| p.to_string_lossy().into_owned());
        assert_eq!(long(r"C:\a\b"), Some(r"\\?\C:\a\b".to_string()));
        assert_eq!(long(r"C:\a\.\b\..\c"), Some(r"\\?\C:\a\c".to_string()), "resolved first: the long form is literal");
        assert_eq!(long(r"\\server\share\x\y"), Some(r"\\?\UNC\server\share\x\y".to_string()));
        assert_eq!(long(r"\\?\C:\a\b"), None, "already long");

        // A short path is handed over as it is.
        let short = Path::new(r"C:\a\b.txt");
        assert_eq!(wide_at_any_length(short).ok(), wide(short.as_os_str()));
        // A long one is handed over in the long form.
        let deep = format!(r"C:\{}\file.txt", ["a-folder-with-a-long-name"; 12].join(r"\"));
        assert!(deep.len() > 260);
        let units = wide_at_any_length(Path::new(&deep)).expect("no NUL in it");
        let text = String::from_utf16_lossy(&units[..units.len() - 1]);
        assert_eq!(text, format!(r"\\?\{deep}"));
    }

    #[test]
    fn a_list_of_files_is_laid_out_the_way_explorer_reads_it() {
        let bytes = drop_list(&[PathBuf::from(r"C:\a"), PathBuf::from(r"D:\b c")]).expect("two ordinary paths");
        // The header: where the list begins, an unused point, and "wide".
        assert_eq!(&bytes[..DROP_HEADER], &[20, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0]);
        let units: Vec<u16> = bytes[DROP_HEADER..].chunks_exact(2).map(|b| u16::from_le_bytes([b[0], b[1]])).collect();
        assert_eq!(String::from_utf16_lossy(&units), "C:\\a\0D:\\b c\0\0", "each ends in a NUL, and the list in one more");
        assert_eq!(bytes.len() % 2, 0);

        // Names that would break the list are refused, not written.
        assert!(drop_list(&[PathBuf::new()]).is_err(), "an empty name would end the list early");
        assert!(drop_list(&[PathBuf::from("C:\\a\0b")]).is_err(), "a NUL would make one name two");
    }

    // ---- renaming, on a real disk ------------------------------------------------------

    #[test]
    fn a_rename_never_replaces_what_is_there() {
        let s = Scratch::new("rename");
        let a = s.file("a.txt", b"alpha");
        let b = s.at("b.txt");
        rename_no_replace(&a, &b).expect("a free name");
        assert_eq!(s.names(), ["b.txt"]);

        // A name that is taken: refused, by the system, with both left as they were.
        let c = s.file("c.txt", b"gamma");
        let e = rename_no_replace(&c, &b).expect_err("b.txt is taken");
        assert_eq!(e.kind(), io::ErrorKind::AlreadyExists, "{e}");
        assert_eq!(fs::read(&b).expect("read b"), b"alpha");
        assert_eq!(fs::read(&c).expect("read c"), b"gamma");

        // The same for folders, in both directions.
        let folder = s.at("folder");
        fs::create_dir(&folder).expect("mkdir");
        assert_eq!(rename_no_replace(&c, &folder).expect_err("taken by a folder").kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(rename_no_replace(&folder, &c).expect_err("taken by a file").kind(), io::ErrorKind::AlreadyExists);
        rename_no_replace(&folder, &s.at("renamed")).expect("a folder to a free name");

        // Something that is not there.
        let e = rename_no_replace(&s.at("missing.txt"), &s.at("anything.txt")).expect_err("nothing to rename");
        assert_eq!(e.kind(), io::ErrorKind::NotFound, "{e}");

        // Only the case changes: it is the same entry, so it is allowed, and
        // the folder then lists the new spelling.
        rename_no_replace(&c, &s.at("C.TXT")).expect("a change of case");
        assert_eq!(s.names(), ["C.TXT", "b.txt", "renamed"]);
        assert_eq!(fs::read(s.at("C.TXT")).expect("read"), b"gamma");

        // A path with a NUL in it is refused before the system sees it.
        let e = rename_no_replace(Path::new("C:\\a\0b"), &b).expect_err("a NUL");
        assert_eq!(e.kind(), io::ErrorKind::InvalidInput);
    }

    #[test]
    fn a_rename_works_at_any_length_of_path() {
        let s = Scratch::new("long");
        let mut deep = s.at("");
        while deep.as_os_str().len() < 300 {
            deep.push("a-folder-with-a-fairly-long-name-to-get-there-quickly");
        }
        fs::create_dir_all(&deep).expect("the standard library makes long paths");
        let a = deep.join("a.txt");
        fs::write(&a, b"deep").expect("write");
        assert!(a.as_os_str().len() > 300);

        let b = deep.join("b.txt");
        rename_no_replace(&a, &b).expect("a rename far past 260 characters");
        assert!(!a.exists());
        assert_eq!(fs::read(&b).expect("read"), b"deep");

        fs::write(&a, b"another").expect("write");
        assert_eq!(rename_no_replace(&a, &b).expect_err("taken").kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read(&b).expect("read"), b"deep", "and still nothing is replaced");
    }

    /// A folder on a drive other than the one the scratch folders are on.
    /// GitHub's Windows machines have one; most others do not.
    fn another_drive() -> Option<PathBuf> {
        let here = std::env::temp_dir();
        let Some(Component::Prefix(home)) = here.components().next() else { return None };
        let there = PathBuf::from(std::env::var_os("RUNNER_TEMP")?);
        let Some(Component::Prefix(other)) = there.components().next() else { return None };
        let same = home.as_os_str().to_string_lossy().eq_ignore_ascii_case(&other.as_os_str().to_string_lossy());
        (!same && there.is_dir()).then_some(there)
    }

    #[test]
    fn a_rename_does_not_reach_across_drives() {
        let Some(there) = another_drive() else {
            // Nothing to test with one drive. That is not a pass, only an
            // absence, and on a build machine it is said by failing.
            assert!(!must_run(), "no second drive was found through RUNNER_TEMP, so the test did not run");
            eprintln!("SKIPPED: there is no second drive to rename to");
            return;
        };
        let s = Scratch::new("drives");
        let far = Scratch::in_folder(&there, "drives");
        let a = s.file("a.txt", b"stays");
        let e = rename_no_replace(&a, &far.at("a.txt")).expect_err("another drive");
        assert_eq!(e.kind(), io::ErrorKind::CrossesDevices, "{e}");
        assert_eq!(fs::read(&a).expect("read"), b"stays", "it is where it was");
        assert!(far.names().is_empty(), "and nothing arrived");

        // A folder is refused the same way.
        fs::create_dir(s.at("folder")).expect("mkdir");
        s.file("folder/inside.txt", b"x");
        let e = rename_no_replace(&s.at("folder"), &far.at("folder")).expect_err("another drive");
        assert!(
            matches!(e.kind(), io::ErrorKind::CrossesDevices | io::ErrorKind::PermissionDenied),
            "a folder across drives: {e}"
        );
        assert!(s.at("folder/inside.txt").is_file());
        assert!(far.names().is_empty());
    }

    // ---- the Recycle Bin, for real ---------------------------------------------------
    //
    // These put small files with names beginning `sift-win32-` into the
    // Recycle Bin of whoever runs them, and leave them there.

    #[test]
    fn a_file_goes_to_the_recycle_bin_and_windows_says_so() {
        let s = Scratch::new("bin");
        let file = s.file("to-the-bin.txt", b"recycle me");
        let before = recycle_bin_items(&file);

        assert_eq!(trash(std::slice::from_ref(&file)), Ok(Trashed { recycled: 1, stopped_by: None }));
        assert!(is_gone(&file), "it is no longer where it was");
        assert!(s.names().is_empty());

        // And the bin has something it did not have before. Other tests
        // recycle at the same time, so it may have gained more than one.
        match (before, recycle_bin_items(&file)) {
            (Some(before), Some(after)) => assert!(after > before, "the bin held {before} and now holds {after}"),
            other => assert!(!must_run(), "the Recycle Bin could not be asked what it holds: {other:?}"),
        }
    }

    #[test]
    fn a_folder_goes_to_the_bin_whole_and_several_things_go_together() {
        let s = Scratch::new("bin-folder");
        s.file("folder/a.txt", b"a");
        s.file("folder/inner/b.txt", b"bb");
        let folder = s.at("folder");
        assert_eq!(trash(std::slice::from_ref(&folder)), Ok(Trashed { recycled: 1, stopped_by: None }));
        assert!(is_gone(&folder));

        let one = s.file("one.txt", b"1");
        let two = s.file("two with spaces and ünïcödé.txt", b"2");
        s.file("another/x.txt", b"x");
        let three = s.at("another");
        let kept = s.file("kept.txt", b"not asked for");
        assert_eq!(trash(&[one, two, three]), Ok(Trashed { recycled: 3, stopped_by: None }));
        assert_eq!(s.names(), ["kept.txt"], "only what was named went");
        assert_eq!(fs::read(kept).expect("read"), b"not asked for");
    }

    #[test]
    fn something_that_is_not_there_keeps_the_rest_out_of_the_bin_too() {
        let s = Scratch::new("bin-missing");
        let here = s.file("here.txt", b"x");
        let missing = s.at("missing.txt");
        match trash(&[here.clone(), missing.clone()]) {
            Ok(Trashed { recycled: 0, stopped_by: Some(TrashError::Item { path, code }) }) => {
                assert_eq!(path, missing);
                assert!(code < 0, "a failure code: {code:#010X}");
            }
            other => panic!("expected the missing one to stop it before anything was done, got {other:?}"),
        }
        assert!(here.is_file(), "nothing was performed");
    }

    #[test]
    fn a_file_another_program_holds_stays_and_is_named() {
        use std::os::windows::fs::OpenOptionsExt;
        let s = Scratch::new("bin-held");
        let held = s.file("held.txt", b"in use");
        // Open with no sharing at all, which is what an editor that locks its
        // file does. It cannot be moved while this handle is open.
        let handle = fs::OpenOptions::new().read(true).share_mode(0).open(&held).expect("open exclusively");

        match trash(std::slice::from_ref(&held)) {
            Ok(Trashed { recycled: 0, stopped_by: Some(TrashError::Item { path, code }) }) => {
                assert_eq!(path.file_name(), held.file_name(), "{}", path.display());
                assert!(code < 0, "a failure code: {code:#010X}");
            }
            other => panic!("expected the held file to be refused, got {other:?}"),
        }
        assert!(held.is_file(), "it is still there");
        drop(handle);
        assert_eq!(fs::read(&held).expect("read"), b"in use", "and whole");

        // Once it is let go of, it goes.
        assert_eq!(trash(std::slice::from_ref(&held)), Ok(Trashed { recycled: 1, stopped_by: None }));
        assert!(is_gone(&held));
    }

    /// `path` as it is reached through this computer's own administrative
    /// share: `C:\x` becomes `\\localhost\C$\x`. To Windows that is a network
    /// place, and a network place has no Recycle Bin.
    fn through_the_network(path: &Path) -> Option<PathBuf> {
        let mut parts = path.components();
        let Some(Component::Prefix(prefix)) = parts.next() else { return None };
        let Prefix::Disk(letter) = prefix.kind() else { return None };
        let mut out = PathBuf::from(format!(r"\\localhost\{}$\", char::from(letter)));
        out.extend(parts.filter(|part| matches!(part, Component::Normal(_))));
        Some(out)
    }

    /// The test that matters most. Windows destroys what the Recycle Bin
    /// cannot hold, and with its windows switched off it does not ask first.
    /// A file on a network place is such a thing. It must still be there
    /// afterwards.
    #[test]
    fn what_the_recycle_bin_cannot_hold_is_left_alone_not_destroyed() {
        let s = Scratch::new("bin-none");
        let local = s.file("on-a-share.txt", b"must survive");
        let Some(shared) = through_the_network(&local).filter(|p| p.is_file()) else {
            assert!(!must_run(), "this computer's own share could not be reached, so the test did not run");
            eprintln!("SKIPPED: this computer's own share could not be reached");
            return;
        };

        // Asked the ordinary way, it is refused before Windows hears of it:
        // how much the bin of a network place holds, if it has one, is not
        // kept where Sift can read it.
        assert_eq!(trash(std::slice::from_ref(&shared)), Err(TrashError::NoBin { path: shared.clone() }));
        assert_eq!(fs::read(&local).expect("read"), b"must survive");
        // And so is everything that was asked for with it.
        let first = s.file("first.txt", b"1");
        let last = s.file("last.txt", b"3");
        let together = [first.clone(), shared.clone(), last.clone()];
        assert_eq!(trash(&together), Err(TrashError::NoBin { path: shared.clone() }));
        assert!(local.is_file() && first.is_file() && last.is_file(), "nothing was touched");

        // Behind that check stands the listener. Handed to Windows all the
        // same, as if the first check had been wrong about the place, the
        // file is still not destroyed: Windows says it is not going to the
        // bin, and is stopped there.
        let _com = Apartment::enter();
        let wide = |path: &PathBuf| recyclable(path).expect("a full path");
        let out = hand_over(std::slice::from_ref(&shared), &[wide(&shared)]);
        assert!(local.is_file(), "the file is gone: {out:?}");
        assert_eq!(fs::read(&local).expect("read"), b"must survive");
        match out {
            Ok(Trashed { recycled: 0, stopped_by: Some(TrashError::NoBin { path }) }) => {
                assert_eq!(path.file_name(), shared.file_name(), "{}", path.display());
            }
            other => panic!("expected it to be stopped for having no bin to go to, got {other:?}"),
        }

        // With something recyclable asked for first: that one goes, the one
        // without a bin stops everything after it, and nothing is destroyed.
        let out = hand_over(&together, &[wide(&first), wide(&shared), wide(&last)]);
        assert!(local.is_file(), "the file is gone: {out:?}");
        assert!(last.is_file(), "what came after the stop was not touched: {out:?}");
        match out {
            Ok(Trashed { recycled, stopped_by: Some(TrashError::NoBin { .. }) }) => {
                assert_eq!(recycled, usize::from(is_gone(&first)), "the count is what actually went");
            }
            other => panic!("expected a stop, got {other:?}"),
        }
    }

    #[test]
    fn what_is_asked_for_must_fit_the_bin_all_of_it_together() {
        const MB: u64 = 1024 * 1024;
        let (big, small) = (Path::new(r"C:\w\big.iso"), Path::new(r"C:\w\small.txt"));
        let too_large = |path: &Path, items: usize| Err(TrashError::TooLarge { path: path.to_path_buf(), items });
        // Room to spare.
        assert_eq!(fits(10 * MB, 3 * MB, 2, (big, 2 * MB)), Ok(()));
        // One thing larger than the bin is named, however many came with it.
        assert_eq!(fits(MB, 3 * MB + 10, 5, (big, 3 * MB)), too_large(big, 1));
        // Each of them fits and all of them do not: that is said of them all.
        assert_eq!(fits(MB, MB + MB / 5, 2, (small, MB * 3 / 5)), too_large(small, 2));
        // As large as the bin is too large; a byte less is not.
        assert_eq!(fits(MB, MB, 1, (big, MB)), too_large(big, 1));
        assert_eq!(fits(MB, MB - 1, 1, (big, MB - 1)), Ok(()));
        // A bin of no size holds nothing, not even an empty file.
        assert_eq!(fits(0, 0, 1, (small, 0)), too_large(small, 1));
    }

    #[test]
    fn a_folder_weighs_what_is_in_it_in_whole_clusters() {
        let s = Scratch::new("weight");
        s.file("album/empty.bin", b"");
        s.file("album/one-byte.bin", b"x");
        s.file("album/a-cluster.bin", &[0u8; 4096]);
        s.file("album/and-a-byte.bin", &[0u8; 4097]);
        s.file("album/inner/deep.bin", &[0u8; 10_000]);
        let weigh = |rel: &str, cluster: u64| weight(&s.at(rel), cluster).expect("weigh");
        // A file is its own size, rounded up to whole clusters.
        assert_eq!(weigh("album/empty.bin", 4096), 0);
        assert_eq!(weigh("album/one-byte.bin", 4096), 4096);
        assert_eq!(weigh("album/a-cluster.bin", 4096), 4096);
        assert_eq!(weigh("album/and-a-byte.bin", 4096), 8192);
        // A folder is everything in it, and a cluster for each folder: two
        // folders, then the four files that have anything in them, the last
        // of which takes three clusters.
        assert_eq!(weigh("album", 4096), 2 * 4096 + (4096 + 4096 + 8192 + 12_288));
        assert_eq!(weigh("album", 1), 2 + (1 + 4096 + 4097 + 10_000));
        // What is not there has no weight to give.
        assert_eq!(weight(&s.at("nothing"), 4096).expect_err("missing").kind(), io::ErrorKind::NotFound);

        // The drive this is on is found, and it has a name of its own.
        let root = mounted_at(&s.at("album")).expect("the drive it is on");
        let id = volume_id(&root).expect("a drive of this computer has a name");
        assert!(id.starts_with('{') && id.ends_with('}'), "{id}");
        assert!(cluster_of(&root) >= 512);
        // And Windows has a size recorded for its bin. Without one, nothing
        // on the drive could be deleted at all.
        match bin_room(&root, &id) {
            Some(room) => assert!(room > 0, "the bin of {id} has no size"),
            None => assert!(!must_run(), "no size is recorded for the bin of {id}"),
        }
    }

    #[test]
    fn a_name_windows_would_take_for_its_neighbour_never_reaches_the_bin() {
        let s = Scratch::new("bin-neighbour");
        let neighbour = s.file("report", b"the neighbour");
        // The long form of a path is taken as it is written, which is the only
        // way to make a name that ends in a dot.
        let exact = fs::canonicalize(&s.0).expect("the folder's long form");
        fs::write(exact.join("report."), b"dotted").expect("a name ending in a dot, made the long way");
        assert_eq!(s.names(), ["report", "report."], "the folder lists both");

        // Asked to delete the dotted one, Windows would delete the other.
        let dotted = s.at("report.");
        assert_eq!(trash(std::slice::from_ref(&dotted)), Err(TrashError::UnsafePath { path: dotted }));
        assert_eq!(s.names(), ["report", "report."]);
        assert_eq!(fs::read(neighbour).expect("read"), b"the neighbour");
        assert_eq!(fs::read(exact.join("report.")).expect("read the long way"), b"dotted");
    }
}
