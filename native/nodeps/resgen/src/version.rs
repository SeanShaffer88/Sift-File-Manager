//! `VS_VERSIONINFO`: the block behind Explorer's file-properties dialog.
//!
//! The structure is nested length-prefixed blocks, every one of them 32-bit aligned:
//!
//! ```text
//! VS_VERSIONINFO      (key "VS_VERSION_INFO", wValueLength = 52, binary payload)
//! ├─ VS_FIXEDFILEINFO     52 bytes, the version numbers Explorer sorts by
//! ├─ StringFileInfo        key "StringFileInfo", wValueLength = 0
//! │  └─ "040904B0"         language + code page, wValueLength = 0
//! │     └─ "CompanyName" …  wValueLength = UTF-16 units, including the null
//! └─ VarFileInfo           key "VarFileInfo", wValueLength = 0
//!    └─ "Translation"      wValueLength = 4, one language/codepage pair
//! ```
//!
//! The two fields that are wrong in most hand-written versions of this code:
//!
//! * `wValueLength` means **bytes** for the binary blocks and **UTF-16 units** for
//!   the string blocks. Setting a string block's to a byte count still loads, and
//!   the Properties dialog then shows the wrong text, which is why this is worth
//!   getting exactly right rather than approximately.
//! * `wLength` covers the block, its key and its padding. It is not the payload
//!   length, and a block whose `wLength` disagrees with its contents makes every
//!   block after it garbage.
//!
//! And one that was wrong here, in release 1.1.0: the structure is called
//! `VS_VERSIONINFO` and the key it must carry is spelled `VS_VERSION_INFO`, with
//! one more underscore. Windows finds the block by that key. With the
//! structure's name written there instead, everything else about the block was
//! right, the linker accepted it, the resource was in the finished program — and
//! Windows read none of it: no version, no description, no publisher in the
//! file's properties. Nothing failed, because nothing asked Windows. CI now
//! does (`.github/scripts/check-pe-resources.ps1`).

// The padding and string helpers exist for this structure only, so they live here
// rather than in the crate root where they would look shared and invite reuse.

/// Pad `buf` with zeroes to a 32-bit multiple.
fn align4(buf: &mut Vec<u8>) {
    while buf.len() % 4 != 0 {
        buf.push(0);
    }
}

/// Append `s` as a null-terminated UTF-16 string.
fn push_wide(out: &mut Vec<u8>, s: &str) {
    for unit in s.encode_utf16() {
        out.extend_from_slice(&unit.to_le_bytes());
    }
    out.extend_from_slice(&0u16.to_le_bytes());
}

/// The four numeric parts Windows displays and sorts on.
pub type FourPart = (u16, u16, u16, u16);

/// The app's identity as Windows' file properties show it.
#[derive(Clone, Copy, Debug)]
pub struct VersionInfo<'a> {
    pub file_description: &'a str,
    pub product_name: &'a str,
    pub company: &'a str,
    pub copyright: &'a str,
    pub file_version: FourPart,
    pub product_version: FourPart,
    pub original_filename: &'a str,
    pub internal_name: &'a str,
}

/// `VS_FFI_SIGNATURE`.
const SIGNATURE: u32 = 0xFEEF_04BD;
/// `VS_FFI_STRUCVERSION`.
const STRUC_VERSION: u32 = 0x0001_0000;
/// `VOS_NT_WINDOWS32`.
const FILE_OS: u32 = 0x0004_0004;
/// `VFT_APP`.
const FILE_TYPE: u32 = 0x0000_0001;
/// en-US, Unicode. The same value appears in the string block's key as "040904B0".
const LANG_EN_US: u16 = 0x0409;
const CODEPAGE_UNICODE: u16 = 0x04B0;

/// Serialise the whole `VS_VERSIONINFO` block.
#[must_use]
pub fn version_info(info: &VersionInfo<'_>) -> Vec<u8> {
    // --- VS_FIXEDFILEINFO, exactly 13 u32s, always 52 bytes.
    let mut fixed = Vec::with_capacity(52);
    for v in [SIGNATURE, STRUC_VERSION] {
        fixed.extend_from_slice(&v.to_le_bytes());
    }
    // MS packs the two most significant parts, LS the two least significant ones.
    // Swapping them is how a build reports 0.1.0.0 as 0.0.1.0 in the shell.
    for (ms, ls) in [
        pack(info.file_version),
        pack(info.product_version),
    ] {
        fixed.extend_from_slice(&ms.to_le_bytes());
        fixed.extend_from_slice(&ls.to_le_bytes());
    }
    fixed.extend_from_slice(&0x3Fu32.to_le_bytes()); // dwFileFlagMask
    fixed.extend_from_slice(&0u32.to_le_bytes()); // dwFileFlags: no debug/prerelease
    fixed.extend_from_slice(&FILE_OS.to_le_bytes());
    fixed.extend_from_slice(&FILE_TYPE.to_le_bytes());
    fixed.extend_from_slice(&0u32.to_le_bytes()); // dwFileSubtype
    fixed.extend_from_slice(&0u32.to_le_bytes()); // dwFileDateMS
    fixed.extend_from_slice(&0u32.to_le_bytes()); // dwFileDateLS
    debug_assert_eq!(fixed.len(), 52);

    // --- StringFileInfo children, in the order Explorer reads them.
    let file_version = fmt_version(info.file_version);
    let product_version = fmt_version(info.product_version);
    let mut strings = Vec::new();
    for (key, value) in [
        ("CompanyName", info.company),
        ("FileDescription", info.file_description),
        ("FileVersion", file_version.as_str()),
        ("InternalName", info.internal_name),
        ("LegalCopyright", info.copyright),
        ("OriginalFilename", info.original_filename),
        ("ProductName", info.product_name),
        ("ProductVersion", product_version.as_str()),
    ] {
        push_string_block(&mut strings, key, value);
    }

    // The language/codepage sub-block is a key with no payload of its own.
    let table = block("040904B0", 0, &strings, true);
    let string_file_info = block("StringFileInfo", 0, &table, true);

    // --- VarFileInfo / Translation: one language and code page pair, 4 bytes.
    let mut translation = Vec::new();
    translation.extend_from_slice(&LANG_EN_US.to_le_bytes());
    translation.extend_from_slice(&CODEPAGE_UNICODE.to_le_bytes());
    let translation_block = block("Translation", 4, &translation, false);
    let var_file_info = block("VarFileInfo", 0, &translation_block, true);

    let mut payload = fixed;
    payload.extend_from_slice(&string_file_info);
    payload.extend_from_slice(&var_file_info);

    // The root's wValueLength is the byte length of VS_FIXEDFILEINFO, not of the
    // whole block: everything after it is children, not value.
    block(ROOT_KEY, 52, &payload, false)
}

/// The key of the root block. Not the structure's name: see the top of this file.
pub const ROOT_KEY: &str = "VS_VERSION_INFO";

/// One `wLength`/`wValueLength`/`wType`/key/payload record.
///
/// `text` selects the meaning of `value_len`: unit count for string blocks, bytes
/// for binary ones. `W` fields, per the structure.
fn block(key: &str, value_len: u16, payload: &[u8], text: bool) -> Vec<u8> {
    let mut head = Vec::new();
    head.extend_from_slice(&0u16.to_le_bytes()); // wLength, patched below
    head.extend_from_slice(&value_len.to_le_bytes());
    head.extend_from_slice(&u16::from(text).to_le_bytes());
    push_wide(&mut head, key);
    // The payload is aligned relative to the block's own start, and the 6-byte
    // prefix means that is *not* the same as aligning the key in isolation. Keys whose
    // length lands the header off a 4-byte boundary need the padding: the root's does
    // (6 + 32 = 38, so VS_FIXEDFILEINFO starts at 40), and so does `040904B0`
    // (6 + 18 = 24 after padding, 22 without).
    align4(&mut head);

    let mut out = head;
    out.extend_from_slice(payload);
    // Blocks after this one must start aligned, and the caller concatenates them.
    align4(&mut out);

    // `wLength` covers the block *including* its padding, so it is patched once the
    // padding is known. Computing it earlier leaves the field short and every block
    // after this one reads as garbage with no error anywhere.
    let total = u16::try_from(out.len()).expect("version block larger than 65535 bytes");
    out[0..2].copy_from_slice(&total.to_le_bytes());
    out
}

fn push_string_block(out: &mut Vec<u8>, key: &str, value: &str) {
    let mut payload = Vec::new();
    push_wide(&mut payload, value);
    align4(&mut payload);
    // Unit count including the null terminator, not a byte count.
    let units = u16::try_from(value.encode_utf16().count() + 1).unwrap_or(u16::MAX);
    out.extend_from_slice(&block(key, units, &payload, true));
}

/// Pack four parts into the `MS`/`LS` double-word pair each version is stored as.
fn pack((a, b, c, d): FourPart) -> (u32, u32) {
    let ms = (u32::from(a) << 16) | u32::from(b);
    let ls = (u32::from(c) << 16) | u32::from(d);
    (ms, ls)
}

fn fmt_version((a, b, c, d): FourPart) -> String {
    format!("{a}.{b}.{c}.{d}")
}
