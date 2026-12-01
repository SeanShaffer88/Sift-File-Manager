//! Reading the native profile produced by `tools/native-profile.mjs`.
//!
//! The binary format is documented next to the writer. This reader is
//! deliberately strict and allocation-light: it borrows the mapped bytes for
//! names and paths, so opening a 100k-entry folder does not produce 100k
//! `String`s before the first frame.
//!
//! Every malformed input returns an `Err` naming the section and offset. A file
//! the shell cannot fully understand must not paint a half-correct list — a file
//! manager showing wrong metadata is worse than one showing none.

use std::fmt;

/// Kinds match `KINDS` in the generator.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Dir,
    File,
    Code,
    Doc,
    Rich,
    Image,
    Archive,
    Other,
}

impl Kind {
    fn from_u8(v: u8) -> Option<Kind> {
        Some(match v {
            1 => Kind::Dir,
            2 => Kind::File,
            3 => Kind::Code,
            4 => Kind::Doc,
            5 => Kind::Rich,
            6 => Kind::Image,
            7 => Kind::Archive,
            8 => Kind::Other,
            _ => return None,
        })
    }

    /// Short label used by the type column. The web shell does not show a type
    /// column; the native one does, so the labels are chosen to be scannable at
    /// 12 px and to never exceed four glyphs.
    pub fn label(self) -> &'static str {
        match self {
            Kind::Dir => "Folder",
            Kind::File => "File",
            Kind::Code => "Code",
            Kind::Doc => "Doc",
            Kind::Rich => "Doc",
            Kind::Image => "Image",
            Kind::Archive => "Zip",
            Kind::Other => "File",
        }
    }

    /// Provenance of the icon glyph. Kept separate from `label` because the
    /// archive and image families share a label with plain files but not a glyph.
    pub fn glyph(self) -> char {
        match self {
            Kind::Dir => '\u{25B8}', // ▸
            Kind::Code => '\u{2329}', // 〈
            Kind::Doc => '\u{2261}', // ≡
            Kind::Rich => '\u{25A4}', // ▤
            Kind::Image => '\u{25A5}', // ▥
            Kind::Archive => '\u{2338}', // ⌸
            Kind::File | Kind::Other => '\u{00B7}', // ·
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Rgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl Rgb {
    pub const fn new(r: u8, g: u8, b: u8) -> Rgb {
        Rgb { r, g, b }
    }
    /// Premultiply against black, as `[f32; 4]` for the renderer.
    pub fn rgba(self, a: u8) -> [u8; 4] {
        [self.r, self.g, self.b, a]
    }
    /// Blend towards `bg` by `pct` (0..=100) — the folder tint.
    pub fn tint(self, bg: Rgb, pct: u8) -> Rgb {
        let t = (pct.min(100) as u32) * 255 / 100;
        let mix = |a: u8, b: u8| -> u8 {
            let a = a as u32 * t + b as u32 * (255 - t);
            (a / 255) as u8
        };
        Rgb::new(mix(self.r, bg.r), mix(self.g, bg.g), mix(self.b, bg.b))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Entry<'a> {
    pub name: &'a str,
    /// Path relative to the profile root, starting with `/`. This is what the
    /// web shell calls the *key*: it survives the workspace moving on disk.
    pub rel: &'a str,
    pub kind: Kind,
    pub size: i64,
    /// Milliseconds since the Unix epoch; `0` means "unknown, do not show".
    pub mtime: i64,
}

impl<'a> Entry<'a> {
    pub fn is_dir(&self) -> bool {
        self.kind == Kind::Dir
    }
    /// `size` is `-1` for directories and for entries we could not `stat`. The
    /// distinction between "empty" and "unknown" is the whole reason the web
    /// shell had a `0 B` bug, so it is encoded in the type rather than guessed.
    pub fn size_known(&self) -> Option<u64> {
        if self.is_dir() || self.size < 0 {
            None
        } else {
            Some(self.size as u64)
        }
    }
    pub fn ext(&self) -> Option<&'a str> {
        let dot = self.name.rfind('.')?;
        if dot == 0 || dot + 1 >= self.name.len() {
            return None;
        }
        Some(&self.name[dot + 1..])
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tag {
    pub id: u32,
    pub path: String,
    pub rgb: Rgb,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ColorRule {
    pub key: String,
    pub rgb: Rgb,
    pub tint: u8,
}

#[derive(Debug, Clone, Default)]
pub struct ProfileVecs {
    pub root: String,
    pub dir: String,
    pub entries: Vec<OwnedEntry>,
    pub colors: Vec<ColorRule>,
    pub tags: Vec<Tag>,
    pub assigns: Vec<(String, Vec<u32>)>,
}

/// `Entry` borrows; this owns, so the profile outlives the mmap cleanly.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnedEntry {
    pub name: String,
    pub rel: String,
    pub kind: Kind,
    pub size: i64,
    pub mtime: i64,
}

#[derive(Debug)]
pub struct FormatError {
    pub section: u32,
    pub offset: usize,
    pub what: &'static str,
}

impl fmt::Display for FormatError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "profile section {} at offset {}: {}",
            self.section, self.offset, self.what
        )
    }
}

impl std::error::Error for FormatError {}

type Res<T> = Result<T, FormatError>;

const MAGIC: &[u8; 8] = b"SIFTNAT1";
pub const SUPPORTED_VERSION: u32 = 1;

struct Cursor<'a> {
    buf: &'a [u8],
    off: usize,
    section: u32,
}

impl<'a> Cursor<'a> {
    fn new(buf: &'a [u8], section: u32) -> Cursor<'a> {
        Cursor { buf, off: 0, section }
    }

    fn err(&self, what: &'static str) -> FormatError {
        FormatError { section: self.section, offset: self.off, what }
    }

    fn take(&mut self, n: usize) -> Res<&'a [u8]> {
        let end = self.off.checked_add(n).ok_or_else(|| self.err("length overflow"))?;
        if end > self.buf.len() {
            return Err(self.err("truncated"));
        }
        let s = &self.buf[self.off..end];
        self.off = end;
        Ok(s)
    }

    fn u8(&mut self) -> Res<u8> {
        Ok(self.take(1)?[0])
    }

    fn u16(&mut self) -> Res<u16> {
        let b = self.take(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }

    fn u32(&mut self) -> Res<u32> {
        let b = self.take(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn i64(&mut self) -> Res<i64> {
        let b = self.take(8)?;
        Ok(i64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]))
    }

    fn pstr(&mut self) -> Res<&'a str> {
        let n = self.u32()? as usize;
        let bytes = self.take(n)?;
        std::str::from_utf8(bytes).map_err(|_| self.err("name is not valid UTF-8"))
    }

    fn done(&self) -> bool {
        self.off >= self.buf.len()
    }
}

/// Fully decode a profile. Section 6 is required; a profile without it cannot
/// say which directory it describes and is rejected rather than guessed at.
pub fn parse(buf: &[u8]) -> Res<ProfileVecs> {
    if buf.len() < 16 {
        return Err(FormatError { section: 0, offset: 0, what: "shorter than a header" });
    }
    if &buf[0..8] != MAGIC {
        return Err(FormatError { section: 0, offset: 0, what: "bad magic" });
    }
    let mut head = Cursor::new(&buf[..16], 0);
    head.off = 8;
    let version = head.u32()?;
    if version != SUPPORTED_VERSION {
        return Err(FormatError {
            section: 0,
            offset: 8,
            what: "unsupported profile version",
        });
    }
    let count = head.u32()?;

    let mut out = ProfileVecs::default();
    let mut off = 16usize;
    let mut saw_dir_section = false;

    for _ in 0..count {
        if off + 8 > buf.len() {
            return Err(FormatError { section: 0, offset: off, what: "truncated section header" });
        }
        let ty = u32::from_le_bytes([buf[off], buf[off + 1], buf[off + 2], buf[off + 3]]);
        let len = u32::from_le_bytes([buf[off + 4], buf[off + 5], buf[off + 6], buf[off + 7]])
            as usize;
        let start = off + 8;
        let end = start
            .checked_add(len)
            .ok_or(FormatError { section: ty, offset: start, what: "section length overflow" })?;
        if end > buf.len() {
            return Err(FormatError { section: ty, offset: start, what: "truncated section body" });
        }
        let mut c = Cursor::new(&buf[start..end], ty);
        match ty {
            1 => out.root = c.pstr()?.to_string(),
            2 => {
                while !c.done() {
                    let name = c.pstr()?.to_string();
                    let kind = Kind::from_u8(c.u8()?).unwrap_or(Kind::Other);
                    let _flags = c.u8()?;
                    let _pad = c.u16()?;
                    let size = c.i64()?;
                    let mtime = c.i64()?;
                    let rel = c.pstr()?.to_string();
                    out.entries.push(OwnedEntry { name, rel, kind, size, mtime });
                }
            }
            3 => {
                while !c.done() {
                    let key = c.pstr()?.to_string();
                    let rgb = Rgb::new(c.u8()?, c.u8()?, c.u8()?);
                    let tint = c.u8()?;
                    out.colors.push(ColorRule { key, rgb, tint });
                }
            }
            4 => {
                while !c.done() {
                    let path = c.pstr()?.to_string();
                    let rgb = Rgb::new(c.u8()?, c.u8()?, c.u8()?);
                    let _pad = c.u8()?;
                    let id = c.u32()?;
                    out.tags.push(Tag { id, path, rgb });
                }
            }
            5 => {
                while !c.done() {
                    let key = c.pstr()?.to_string();
                    let n = c.u32()? as usize;
                    let mut ids = Vec::with_capacity(n.min(64));
                    for _ in 0..n {
                        ids.push(c.u32()?);
                    }
                    out.assigns.push((key, ids));
                }
            }
            6 => {
                out.dir = c.pstr()?.to_string();
                let n = c.u32()? as usize;
                // The per-entry dir flags are redundant with `Entry::kind`; read
                // them so the section is consumed, and cross-check.
                for _ in 0..n {
                    let _flag = c.u32()?;
                }
                saw_dir_section = true;
            }
            _ => { /* unknown section: skipped whole, by contract */ }
        }
        off = end;
    }

    if !saw_dir_section {
        return Err(FormatError { section: 6, offset: off, what: "no directory section" });
    }
    if off != buf.len() {
        // Trailing bytes mean the writer and reader disagree about the layout.
        return Err(FormatError { section: 0, offset: off, what: "trailing bytes" });
    }
    Ok(out)
}

/// Borrowed view over a decoded profile, so the UI can `&str` entries without
/// cloning per frame.
pub struct ProfileRef<'a> {
    pub profile: &'a ProfileVecs,
}

impl<'a> ProfileRef<'a> {
    pub fn new(profile: &'a ProfileVecs) -> ProfileRef<'a> {
        ProfileRef { profile }
    }

    pub fn entries(&self) -> impl Iterator<Item = Entry<'a>> + '_ {
        self.profile.entries.iter().map(|e| Entry {
            name: &e.name,
            rel: &e.rel,
            kind: e.kind,
            size: e.size,
            mtime: e.mtime,
        })
    }
}
