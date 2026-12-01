//! Reading the binary profile written by `tools/native-profile.mjs`.
//!
//! A profile is a snapshot the Node engine exports: one directory's entries plus
//! the folder colours, tag definitions and tag assignments from its database. The
//! native shell scans directories itself now; what it still takes from a profile
//! is the metadata it cannot yet read on its own.
//!
//! The decoder is strict. Every malformed input is an [`ProfileError`] naming the
//! section, the offset and the reason; nothing is skipped, defaulted or partially
//! decoded. A file manager showing *almost* the right metadata is worse than one
//! that refuses.
//!
//! Layout, little-endian (the writer documents the same thing):
//!
//! ```text
//! header   "SIFTNAT1", u32 version, u32 section_count
//! section  u32 type, u32 byte_len, payload
//!   1 ROOT    pstr root
//!   2 ENTRY   repeated: pstr name, u8 kind, u8 flags, u16 pad, i64 size, i64 mtime, pstr rel
//!   3 COLOR   repeated: pstr path_key, u8 r, u8 g, u8 b, u8 tint
//!   4 TAGDEF  repeated: pstr path, u8 r, u8 g, u8 b, u8 pad, u32 id
//!   5 ASSIGN  repeated: pstr path_key, u32 n, u32 tag_id[n]
//!   6 DIR     pstr dir, u32 n, u32 flag[n]
//! pstr     u32 byte length, then that many UTF-8 bytes
//! ```

use crate::entry::{Entry, Kind, Listing};
use crate::geom::Color;
use crate::meta::{ColorRule, Metadata, Tag};
use std::fmt;
use std::path::PathBuf;

const MAGIC: &[u8; 8] = b"SIFTNAT1";
pub const SUPPORTED_VERSION: u32 = 1;

/// One entry as the profile records it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileEntry {
    pub name: String,
    /// Path relative to the profile root, starting with `/`.
    pub rel: String,
    pub kind: Kind,
    /// Bytes; negative means the writer could not read it.
    pub size: i64,
    /// Milliseconds since the Unix epoch; zero or negative means unknown.
    pub mtime: i64,
}

/// A decoded profile.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Profile {
    pub root: String,
    pub dir: String,
    pub entries: Vec<ProfileEntry>,
    pub colors: Vec<ColorRule>,
    pub tags: Vec<Tag>,
    pub assigns: Vec<(String, Vec<u32>)>,
}

impl Profile {
    /// The directory the profile describes, as a listing the view model accepts.
    pub fn listing(&self) -> Listing {
        let entries = self
            .entries
            .iter()
            .map(|e| {
                let size = u64::try_from(e.size).ok();
                let modified = if e.mtime > 0 { Some(e.mtime) } else { None };
                Entry::with_kind(&e.name, e.kind, size, modified)
            })
            .collect();
        Listing { dir: PathBuf::from(&self.dir), entries, unreadable: 0 }
    }

    /// The colours and tags, indexed for lookup.
    pub fn metadata(&self, fold_case: bool) -> Metadata {
        Metadata::new(self.colors.clone(), self.tags.clone(), self.assigns.clone(), fold_case)
    }
}

/// Why a profile was rejected.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Problem {
    /// Fewer than the 16 header bytes.
    TooShort,
    /// The first eight bytes are not `SIFTNAT1`: this is not a profile.
    BadMagic,
    /// Written by a different format version than this build reads.
    UnsupportedVersion(u32),
    /// The file ends inside a section header.
    TruncatedSectionHeader,
    /// A section claims more bytes than the file has.
    TruncatedSection,
    /// A field runs past the end of its section.
    TruncatedField,
    /// A length does not fit in memory arithmetic.
    LengthOverflow,
    /// A string is not valid UTF-8.
    InvalidUtf8,
    /// An entry's kind byte is outside the defined range.
    UnknownKind(u8),
    /// There is no directory section, so the profile does not say what it lists.
    MissingDirectory,
    /// Bytes remain after the last declared section: writer and reader disagree.
    TrailingBytes,
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Problem::TooShort => write!(f, "shorter than a header"),
            Problem::BadMagic => write!(f, "bad magic (not a Sift profile)"),
            Problem::UnsupportedVersion(v) => write!(
                f,
                "unsupported profile version {v} (this build reads {SUPPORTED_VERSION}); \
                 regenerate it with tools/native-profile.mjs"
            ),
            Problem::TruncatedSectionHeader => write!(f, "truncated section header"),
            Problem::TruncatedSection => write!(f, "truncated section body"),
            Problem::TruncatedField => write!(f, "truncated field"),
            Problem::LengthOverflow => write!(f, "length overflow"),
            Problem::InvalidUtf8 => write!(f, "text is not valid UTF-8"),
            Problem::UnknownKind(k) => write!(f, "unknown entry kind {k}"),
            Problem::MissingDirectory => write!(f, "no directory section"),
            Problem::TrailingBytes => write!(f, "trailing bytes after the last section"),
        }
    }
}

/// A rejected profile: which section, where in it, and why.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProfileError {
    /// Section type, or 0 for the file header and framing.
    pub section: u32,
    /// Byte offset: within the section's payload, or within the file for section 0.
    pub offset: usize,
    pub problem: Problem,
}

impl fmt::Display for ProfileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "profile section {} at offset {}: {}", self.section, self.offset, self.problem)
    }
}

impl std::error::Error for ProfileError {}

type Res<T> = Result<T, ProfileError>;

fn framing(offset: usize, problem: Problem) -> ProfileError {
    ProfileError { section: 0, offset, problem }
}

struct Cursor<'a> {
    buf: &'a [u8],
    off: usize,
    section: u32,
}

impl<'a> Cursor<'a> {
    fn new(buf: &'a [u8], section: u32) -> Cursor<'a> {
        Cursor { buf, off: 0, section }
    }

    fn err(&self, problem: Problem) -> ProfileError {
        ProfileError { section: self.section, offset: self.off, problem }
    }

    fn take(&mut self, n: usize) -> Res<&'a [u8]> {
        let end = self.off.checked_add(n).ok_or_else(|| self.err(Problem::LengthOverflow))?;
        let Some(s) = self.buf.get(self.off..end) else {
            return Err(self.err(Problem::TruncatedField));
        };
        self.off = end;
        Ok(s)
    }

    fn array<const N: usize>(&mut self) -> Res<[u8; N]> {
        let at = self.err(Problem::TruncatedField);
        self.take(N)?.try_into().map_err(|_| at)
    }

    fn u8(&mut self) -> Res<u8> {
        Ok(self.array::<1>()?[0])
    }

    fn u16(&mut self) -> Res<u16> {
        Ok(u16::from_le_bytes(self.array()?))
    }

    fn u32(&mut self) -> Res<u32> {
        Ok(u32::from_le_bytes(self.array()?))
    }

    fn i64(&mut self) -> Res<i64> {
        Ok(i64::from_le_bytes(self.array()?))
    }

    fn read_len(&mut self) -> Res<usize> {
        let at = self.err(Problem::LengthOverflow);
        usize::try_from(self.u32()?).map_err(|_| at)
    }

    fn pstr(&mut self) -> Res<&'a str> {
        let n = self.read_len()?;
        let at = self.err(Problem::InvalidUtf8);
        let bytes = self.take(n)?;
        std::str::from_utf8(bytes).map_err(|_| at)
    }

    fn color(&mut self) -> Res<Color> {
        Ok(Color::rgb(self.u8()?, self.u8()?, self.u8()?))
    }

    fn done(&self) -> bool {
        self.off >= self.buf.len()
    }
}

/// Decode a profile, or say exactly why not.
pub fn parse(buf: &[u8]) -> Res<Profile> {
    if buf.len() < 16 {
        return Err(framing(0, Problem::TooShort));
    }
    if &buf[0..8] != MAGIC {
        return Err(framing(0, Problem::BadMagic));
    }
    let mut head = Cursor::new(&buf[8..16], 0);
    let version = head.u32()?;
    if version != SUPPORTED_VERSION {
        return Err(framing(8, Problem::UnsupportedVersion(version)));
    }
    let count = head.u32()?;

    let mut out = Profile::default();
    let mut off = 16usize;
    let mut saw_dir_section = false;

    for _ in 0..count {
        let Some(header) = buf.get(off..off.saturating_add(8)) else {
            return Err(framing(off, Problem::TruncatedSectionHeader));
        };
        let mut h = Cursor::new(header, 0);
        let ty = h.u32()?;
        let len = h.read_len()?;
        let start = off + 8;
        let end = start
            .checked_add(len)
            .ok_or(ProfileError { section: ty, offset: start, problem: Problem::LengthOverflow })?;
        let Some(body) = buf.get(start..end) else {
            return Err(ProfileError { section: ty, offset: start, problem: Problem::TruncatedSection });
        };
        let mut c = Cursor::new(body, ty);
        match ty {
            1 => out.root = c.pstr()?.to_string(),
            2 => {
                while !c.done() {
                    let name = c.pstr()?.to_string();
                    let at = c.off;
                    let raw_kind = c.u8()?;
                    let kind = Kind::from_u8(raw_kind).ok_or(ProfileError {
                        section: ty,
                        offset: at,
                        problem: Problem::UnknownKind(raw_kind),
                    })?;
                    let _flags = c.u8()?;
                    let _pad = c.u16()?;
                    let size = c.i64()?;
                    let mtime = c.i64()?;
                    let rel = c.pstr()?.to_string();
                    out.entries.push(ProfileEntry { name, rel, kind, size, mtime });
                }
            }
            3 => {
                while !c.done() {
                    let key = c.pstr()?.to_string();
                    let color = c.color()?;
                    let tint = c.u8()?;
                    out.colors.push(ColorRule { key, color, tint });
                }
            }
            4 => {
                while !c.done() {
                    let path = c.pstr()?.to_string();
                    let color = c.color()?;
                    let _pad = c.u8()?;
                    let id = c.u32()?;
                    out.tags.push(Tag { id, path, color });
                }
            }
            5 => {
                while !c.done() {
                    let key = c.pstr()?.to_string();
                    let n = c.read_len()?;
                    // The count is untrusted: cap the reservation, not the read.
                    let mut ids = Vec::with_capacity(n.min(64));
                    for _ in 0..n {
                        ids.push(c.u32()?);
                    }
                    out.assigns.push((key, ids));
                }
            }
            6 => {
                out.dir = c.pstr()?.to_string();
                let n = c.read_len()?;
                // Per-entry flags, redundant with the entry kinds. Read so the
                // section is fully consumed and a short one is caught.
                for _ in 0..n {
                    let _flag = c.u32()?;
                }
                saw_dir_section = true;
            }
            // Unknown sections are skipped whole: that is what the length prefix
            // is for, and it is the format's only forward-compatibility rule.
            _ => {}
        }
        off = end;
    }

    if !saw_dir_section {
        return Err(ProfileError { section: 6, offset: off, problem: Problem::MissingDirectory });
    }
    if off != buf.len() {
        return Err(framing(off, Problem::TrailingBytes));
    }
    Ok(out)
}
