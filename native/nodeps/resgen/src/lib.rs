//! `.res` writer: the Windows resource table, built without toolchain help.
//!
//! Three modules, one concern each:
//!
//!   `ico`      — read the `.ico` the repository ships into per-image slices
//!   `version`  — serialise `VS_VERSIONINFO`, the block Explorer's Properties reads
//!   this file  — frame each record (`RT_ICON`, `RT_GROUP_ICON`, `RT_MANIFEST`) and
//!                build a group icon directory
//!
//! Windows has two paths to resources. The usual one is `rc.exe`, which parses a
//! `.rc` and emits a COFF object; the build script hands that object to the linker.
//! `rc.exe` ships with the Windows SDK, so a build that depends on it fails on a
//! machine without one — and it can never be exercised from a Linux build. This
//! crate replaces it: the `.res` format is a short, specified sequence of
//! length-prefixed records, so it is written here byte for byte and covered by
//! `cargo test` on every platform.
//!
//! The crate is deliberately dependency-free and platform-neutral: it is a pure
//! transform from bytes to bytes, so it builds and its tests run on the Linux CI job
//! as well as Windows.
//!
//! Layering: purely a data transform (`Resource` in, `Vec<u8>` out). No filesystem,
//! no environment, no OS calls and no raw pointers. The caller decides what to read and
//! where to write. Because nothing here consults the environment, the output is a
//! function of its inputs and CI can compare it byte for byte with a checked-in
//! expectation.
//!
//! Three format rules that produce a file which *looks* valid and is not:
//!
//! * Strings are UTF-16LE with a length prefix counted in **units**, and a numeric id
//!   is stored as a single unit in that position. Using a UTF-8 length here is the
//!   classic way to get a `.res` the linker rejects.
//! * `HeaderSize` is the whole header **including the 8-byte `DataSize`/`HeaderSize`
//!   prefix**: 32 for an ordinal type and name, more if either is a string. MSDN's
//!   wording ("the size of the resource header structure that follows") reads as if it
//!   excludes the prefix, and that reading is wrong.
//! * A 32-byte **null entry is mandatory at offset 0**. It is empty — size 0, header
//!   size 32, type and name both ordinal 0 — and it is the file's practical signature.
//!   `rc` always writes it; LINK rejects a file without one, reporting only
//!   "invalid or corrupt file".
//! * Entry data is padded to a **4-byte** boundary, not to an even length.
//!
//! The fixed tail of a header is `DataVersion`(u32), `MemoryFlags`(u16),
//! `LanguageId`(u16), `Version`(u32), `Characteristics`(u32): 16 bytes. No code page —
//! there is no 2-byte field after `LanguageId`. Each of these cost a CI round trip
//! before it was right, which is why they are listed rather than assumed.
//! * In `VS_VERSIONINFO`, `wValueLength` is a byte count for binary blocks and a
//!   **count of UTF-16 units** for text blocks. A version block with that field
//!   wrong does not fail to load; Explorer just shows blank file properties.

pub mod ico;
pub mod version;

pub use version::{version_info, VersionInfo};

/// `RT_ICON` — one icon image (a single pixel size).
pub const RT_ICON: u16 = 3;
/// `RT_GROUP_ICON` — the directory naming the `RT_ICON` images. This is the record
/// Explorer, the taskbar and `LoadIcon` actually read.
pub const RT_GROUP_ICON: u16 = 14;
/// `RT_VERSION` — the `VS_VERSIONINFO` block behind the file-properties dialog.
pub const RT_VERSION: u16 = 16;
/// `RT_MANIFEST` — the DPI-awareness and common-controls assembly.
pub const RT_MANIFEST: u16 = 24;

/// `CREATEPROCESS_MANIFEST_RESOURCE_ID`. 1, never 0, for an application.
pub const MANIFEST_ID: u16 = 1;
/// The group icon named 1: the one Windows uses when no other is requested.
pub const MAIN_ICON_GROUP_ID: u16 = 1;
/// `VS_VERSIONINFO` is conventionally resource id 1.
pub const VERSION_ID: u16 = 1;

/// Marks a numeric type or name. Where a string would store its length, `0xFFFF` says
/// "the next two bytes are an id".
pub const ORDINAL_SENTINEL: u16 = 0xFFFF;

/// en-US. Not 0: a zero language makes `FindResource` fail under some loaders.
pub const LANGUAGE_EN_US: u16 = 0x0409;

/// `MemoryFlags` for icon and manifest data: `MOVEABLE | PURE | DISCARDABLE`,
/// matching what the SDK's `rc.exe` emits for these types. The discardable bit lets
/// the loader drop artwork that is only needed at startup.
const FLAGS_DEFAULT: u16 = 0x1030;

/// What a resource is called: a numeric id, or a string name.
///
/// Separate from the data so a record cannot be built with a string where the loader
/// expects an id. Both are legal in the format, but they are encoded differently and
/// conflating them is a corruption bug rather than a type error.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Name {
    Id(u16),
    Str(&'static str),
}

/// One record in the `.res` file.
///
/// There is deliberately no code-page field. Code pages belong to the *contents* of a
/// string table, not to the framing; adding one here is what produced a header the
/// linker rejected, because it shifts every field after it by two bytes.
#[derive(Clone, Copy, Debug)]
pub struct Resource<'a> {
    pub type_id: u16,
    pub name: Name,
    pub data: &'a [u8],
    pub language: u16,
}

impl<'a> Resource<'a> {
    /// A binary record with the defaults Sift uses.
    #[must_use]
    pub fn new(type_id: u16, name: Name, data: &'a [u8]) -> Self {
        Self {
            type_id,
            name,
            data,
            language: LANGUAGE_EN_US,
        }
    }

    /// A record whose language differs from the default.
    #[must_use]
    pub fn with_language(mut self, language: u16) -> Self {
        self.language = language;
        self
    }
}

/// Serialise every resource into a `.res` image, in the order given.
///
/// The image always opens with the mandatory null entry, even when `resources` is
/// empty: the entry is what makes the file a 32-bit resource file at all.
#[must_use]
pub fn write(resources: &[Resource<'_>]) -> Vec<u8> {
    let mut out = NULL_ENTRY.to_vec();
    for res in resources {
        write_record(&mut out, res);
    }
    out
}

/// The 32-byte empty entry every Win32 `.res` starts with:
/// size 0, header size 32, type and name both ordinal 0, then zeroes.
const NULL_ENTRY: [u8; 32] = [
    0, 0, 0, 0, // DataSize
    32, 0, 0, 0, // HeaderSize: the whole header, prefix included
    0xFF, 0xFF, 0, 0, // type: ordinal 0
    0xFF, 0xFF, 0, 0, // name: ordinal 0
    0, 0, 0, 0, // DataVersion
    0, 0, // MemoryFlags
    0, 0, // LanguageId
    0, 0, 0, 0, // Version
    0, 0, 0, 0, // Characteristics
];

fn write_record(out: &mut Vec<u8>, res: &Resource<'_>) {
    // The header is the type and name, then exactly five fixed fields, 16 bytes:
    //
    //   DataVersion     u32  a developer version of the body, not the app version
    //   MemoryFlags     u16
    //   LanguageId      u16
    //   Version         u32  the resource's own version, almost always 0
    //   Characteristics u32
    //
    // The two u32 fields after the u16s are the part that is easy to get wrong: with a
    // 2-byte field in either place the header is 14 bytes instead of 16, and link.exe
    // reports LNK1136, "invalid or corrupt file", without saying which structure it
    // could not read.
    let mut header = Vec::new();
    write_name(&mut header, Name::Id(res.type_id));
    write_name(&mut header, res.name);
    header.extend_from_slice(&0u32.to_le_bytes()); // DataVersion
    header.extend_from_slice(&FLAGS_DEFAULT.to_le_bytes()); // MemoryFlags
    header.extend_from_slice(&res.language.to_le_bytes()); // LanguageId
    header.extend_from_slice(&0u32.to_le_bytes()); // Version
    header.extend_from_slice(&0u32.to_le_bytes()); // Characteristics

    let data_len = u32::try_from(res.data.len()).expect("resource larger than 4 GiB");
    // HeaderSize covers the two size fields as well as the header body: seeking to
    // `DataSize + HeaderSize` from the start of the entry must land on the data.
    let header_len =
        u32::try_from(header.len() + 8).expect("resource header larger than 4 GiB");

    out.extend_from_slice(&data_len.to_le_bytes());
    out.extend_from_slice(&header_len.to_le_bytes());
    out.extend_from_slice(&header);
    out.extend_from_slice(res.data);
    // Entries start on a DWORD boundary, so the data is padded to 4 and not merely to
    // an even length. Since the header is always a multiple of 4 here, padding the
    // whole entry is the same thing.
    while out.len() % 4 != 0 {
        out.push(0);
    }
}

/// Serialise a type or name field.
///
/// An ordinal is marked by the sentinel `0xFFFF` where a string would put its unit
/// count, followed by the 16-bit id: four bytes, same as a string name. Writing the
/// id as a one-character string instead (a length of 1 and the id in the unit slot) is
/// the mistake that produced three LNK1136s here — LINK read the type as the character
/// U+0003 and every structure after it as noise. `rc.exe`, `windres` and `llvm-rc` all
/// agree on `0xFFFF`, and this has to agree with them.
fn write_name(out: &mut Vec<u8>, name: Name) {
    match name {
        Name::Id(id) => {
            out.extend_from_slice(&ORDINAL_SENTINEL.to_le_bytes());
            out.extend_from_slice(&id.to_le_bytes());
        }
        Name::Str(s) => {
            let units: Vec<u16> = s.encode_utf16().collect();
            let len = u16::try_from(units.len()).expect("resource name longer than 65535 units");
            out.extend_from_slice(&len.to_le_bytes());
            for unit in &units {
                out.extend_from_slice(&unit.to_le_bytes());
            }
        }
    }
}

/// Build an `RT_GROUP_ICON` body from the images it refers to.
///
/// The group is a directory pointing at `RT_ICON` records by id, with the same shape
/// as an `.ico` file's `ICONDIR` but a 16-bit id where the file format has a 32-bit
/// offset. Windows picks which image to draw from *this*, so an executable can carry
/// every size and still show a stretched one if the group disagrees with the images.
///
/// Each tuple is `(resource_id, width, height, byte_len, planes, bit_count)`, in the
/// order the loader should consider them.
#[must_use]
pub fn group_icon(images: &[(u16, u32, u32, usize, u16, u16)]) -> Vec<u8> {
    let mut out = Vec::with_capacity(6 + 14 * images.len());
    out.extend_from_slice(&0u16.to_le_bytes()); // reserved
    out.extend_from_slice(&1u16.to_le_bytes()); // type = icon
    let count = u16::try_from(images.len()).expect("more than 65535 icons");
    out.extend_from_slice(&count.to_le_bytes());

    for &(id, w, h, bytes, planes, bits) in images {
        out.push(clamp_dim(w));
        out.push(clamp_dim(h));
        out.push(0); // colour count: 0 means "256 or more", true for 32-bit
        out.push(0); // reserved
        out.extend_from_slice(&planes.to_le_bytes());
        out.extend_from_slice(&bits.to_le_bytes());
        out.extend_from_slice(&u32::try_from(bytes).expect("icon larger than 4 GiB").to_le_bytes());
        out.extend_from_slice(&id.to_le_bytes());
    }
    out
}

/// Everything one of Sift's executables carries, as a finished `.res` image:
/// every image of the icon, the group that names them, the manifest, and the
/// version block.
///
/// `sift.exe` and the setup program are both built from this, so the two cannot
/// come to describe their resources differently.
///
/// Each image becomes an `RT_ICON` numbered from 1, and the group lists the same
/// numbers in the same order. They are built in one loop rather than from two
/// parallel lists: a group that names a number with no image behind it shows a
/// blank icon.
///
/// # Errors
/// The `.ico` could not be read.
pub fn executable(ico: &[u8], manifest: &[u8], version: &VersionInfo<'_>) -> Result<Vec<u8>, ico::IcoError> {
    let images = ico::parse(ico)?;
    let mut group_entries = Vec::with_capacity(images.len());
    let mut records = Vec::with_capacity(images.len() + 3);
    for (i, image) in images.iter().enumerate() {
        // An .ico's own count of images is 16 bits, so there are never more.
        let id = u16::try_from(i + 1).unwrap_or(u16::MAX);
        group_entries.push((id, image.width, image.height, image.data.len(), 1, image.bits));
        records.push(Resource::new(RT_ICON, Name::Id(id), image.data));
    }
    let group = group_icon(&group_entries);
    let version = version_info(version);
    records.push(Resource::new(RT_GROUP_ICON, Name::Id(MAIN_ICON_GROUP_ID), &group));
    records.push(Resource::new(RT_MANIFEST, Name::Id(MANIFEST_ID), manifest));
    records.push(Resource::new(RT_VERSION, Name::Id(VERSION_ID), &version));
    Ok(write(&records))
}

/// A dimension is a single byte, and 256 is spelled 0.
fn clamp_dim(v: u32) -> u8 {
    if v >= 256 {
        0
    } else {
        u8::try_from(v).expect("dimension under 256")
    }
}
