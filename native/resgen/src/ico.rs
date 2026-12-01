//! Read an `.ico` well enough to re-emit it as `RT_ICON` records.
//!
//! The build script needs each image's bytes, its dimensions and its bit depth: the
//! bytes become the resource, and the dimensions have to be repeated in the group
//! directory or Windows draws the 16 px image at 256 px. This is a parser for the one
//! format the repository ships, not a general icon library — it validates the
//! directory and nothing else, because the images themselves are passed through
//! untouched.
//!
//! Sift's `.ico` mixes run-length-encoded BMP images at the small sizes with a PNG at
//! 256 px. That mix is the combination Explorer reads correctly at both ends of the
//! range, and it is invisible here: as far as a resource table is concerned both are
//! opaque byte strings.

/// One image inside an `.ico`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IcoImage<'a> {
    pub width: u32,
    pub height: u32,
    /// Bits per pixel. Repeated in the group directory, so it is read rather than
    /// assumed.
    pub bits: u16,
    /// Palette size for indexed images. Recorded for completeness only: Sift's icons
    /// are all 32-bit, and the group directory always reports 0 ("256 or more") for
    /// them, so nothing acts on this. Kept so a future 8-bit icon is not silently
    /// misread as truecolour.
    pub color_count: u8,
    pub data: &'a [u8],
}

/// Errors are variants rather than strings so a caller can distinguish "wrong file"
/// from "truncated file" and print something a person can act on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IcoError {
    /// Shorter than the 6-byte header.
    TooShort { len: usize },
    /// Reserved field or image type is not 1, so this is not an icon.
    NotAnIcon { reserved: u16, kind: u16 },
    /// The directory claims more entries than the file can hold.
    TruncatedDirectory { count: usize, len: usize },
    /// An entry's offset or length is not representable.
    UnreadableEntry { index: usize },
    /// An entry points past the end of the file.
    EntryOutOfBounds {
        index: usize,
        start: usize,
        end: usize,
        len: usize,
    },
    /// A well-formed directory with no images in it.
    NoImages,
}

impl std::fmt::Display for IcoError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::TooShort { len } => {
                write!(f, "only {len} bytes, shorter than the 6-byte header")
            }
            Self::NotAnIcon { reserved, kind } => write!(
                f,
                "not an icon: reserved field is {reserved}, image type is {kind} (want 0 and 1)"
            ),
            Self::TruncatedDirectory { count, len } => write!(
                f,
                "the directory claims {count} images, which needs {} bytes, but the file is {len}",
                6 + 16 * count
            ),
            Self::UnreadableEntry { index } => {
                write!(f, "entry {index} has an offset or length that cannot be read")
            }
            Self::EntryOutOfBounds {
                index,
                start,
                end,
                len,
            } => write!(
                f,
                "entry {index} occupies bytes {start}..{end}, past the end of a {len}-byte file"
            ),
            Self::NoImages => f.write_str("the icon contains no images"),
        }
    }
}

impl std::error::Error for IcoError {}

/// Parse the directory and slice out each image.
///
/// Only the directory is trusted as far as it can be checked: offsets and lengths are
/// bounds-checked against the file before any slicing happens, so a truncated icon is
/// a typed error rather than a panic inside a build.
pub fn parse(bytes: &[u8]) -> Result<Vec<IcoImage<'_>>, IcoError> {
    if bytes.len() < 6 {
        return Err(IcoError::TooShort { len: bytes.len() });
    }
    let reserved = u16::from_le_bytes([bytes[0], bytes[1]]);
    let kind = u16::from_le_bytes([bytes[2], bytes[3]]);
    if reserved != 0 || kind != 1 {
        return Err(IcoError::NotAnIcon { reserved, kind });
    }

    let count = usize::from(u16::from_le_bytes([bytes[4], bytes[5]]));
    if count == 0 {
        return Err(IcoError::NoImages);
    }
    if bytes.len() < 6 + 16 * count {
        return Err(IcoError::TruncatedDirectory {
            count,
            len: bytes.len(),
        });
    }

    let mut out = Vec::with_capacity(count);
    for index in 0..count {
        let e = 6 + index * 16;
        // A dimension of 0 means 256: the field is one byte and the format reserves 0
        // for the largest size. Reading it as 0 is how a 256 px icon ends up drawn at
        // nothing.
        let width = if bytes[e] == 0 { 256 } else { u32::from(bytes[e]) };
        let height = if bytes[e + 1] == 0 {
            256
        } else {
            u32::from(bytes[e + 1])
        };
        let color_count = bytes[e + 2];
        let bits = u16::from_le_bytes([bytes[e + 6], bytes[e + 7]]);
        let len = u32::from_le_bytes([bytes[e + 8], bytes[e + 9], bytes[e + 10], bytes[e + 11]]);
        let off = u32::from_le_bytes([bytes[e + 12], bytes[e + 13], bytes[e + 14], bytes[e + 15]]);

        let (start, length) = (
            usize::try_from(off).map_err(|_| IcoError::UnreadableEntry { index })?,
            usize::try_from(len).map_err(|_| IcoError::UnreadableEntry { index })?,
        );
        let end = start
            .checked_add(length)
            .ok_or(IcoError::UnreadableEntry { index })?;
        if end > bytes.len() {
            return Err(IcoError::EntryOutOfBounds {
                index,
                start,
                end,
                len: bytes.len(),
            });
        }

        out.push(IcoImage {
            width,
            height,
            bits,
            color_count,
            data: &bytes[start..end],
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Build an `.ico` from `(width, height, payload)` triples. Widths above 255 are
    /// written as 0, which is the format's own encoding for 256.
    fn ico(images: &[(u32, u32, &[u8])]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&u16::try_from(images.len()).unwrap().to_le_bytes());

        let mut offset = 6 + 16 * images.len();
        let mut body = Vec::new();
        for &(w, h, data) in images {
            out.push(if w >= 256 { 0 } else { w as u8 });
            out.push(if h >= 256 { 0 } else { h as u8 });
            out.extend_from_slice(&[0, 0]); // colour count, reserved
            out.extend_from_slice(&1u16.to_le_bytes()); // planes
            out.extend_from_slice(&32u16.to_le_bytes()); // bits
            out.extend_from_slice(&u32::try_from(data.len()).unwrap().to_le_bytes());
            out.extend_from_slice(&u32::try_from(offset).unwrap().to_le_bytes());
            body.extend_from_slice(data);
            offset += data.len();
        }
        out.extend_from_slice(&body);
        out
    }

    #[test]
    fn a_zero_dimension_means_256_and_is_preserved_through_a_round_trip() {
        let file = ico(&[(256, 256, &[1, 2, 3, 4])]);
        let images = parse(&file).unwrap();
        assert_eq!(images.len(), 1);
        assert_eq!((images[0].width, images[0].height), (256, 256));
        assert_eq!(images[0].data, &[1, 2, 3, 4]);
    }

    #[test]
    fn every_image_is_returned_with_its_own_dimensions_and_bytes() {
        let file = ico(&[
            (16, 16, &[0xAA; 8]),
            (32, 32, &[0xBB; 12]),
            (48, 48, &[0xCC; 3]),
        ]);
        let images = parse(&file).unwrap();
        assert_eq!(images.len(), 3);
        assert_eq!(images[0].width, 16);
        assert_eq!(images[1].width, 32);
        assert_eq!(images[2].width, 48);
        assert_eq!(images[2].data, &[0xCC; 3]);
        assert_eq!(images[1].bits, 32);
    }

    #[test]
    fn a_truncated_entry_is_an_error_not_a_slice_past_the_end() {
        let mut file = ico(&[(32, 32, &[1, 2, 3, 4])]);
        file.truncate(file.len() - 1); // the directory still claims 4 bytes
        match parse(&file) {
            Err(IcoError::EntryOutOfBounds { index, .. }) => assert_eq!(index, 0),
            other => panic!("want EntryOutOfBounds, got {other:?}"),
        }
    }

    #[test]
    fn a_png_is_not_an_ico_and_says_so() {
        let png = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
        assert!(matches!(parse(&png), Err(IcoError::NotAnIcon { .. })));
    }

    #[test]
    fn an_empty_directory_is_rejected() {
        let mut file = ico(&[(16, 16, &[0; 4])]);
        file[4] = 0; // count = 0
        file[5] = 0;
        assert_eq!(parse(&file), Err(IcoError::NoImages));
    }

    #[test]
    fn a_stub_shorter_than_the_header_does_not_panic() {
        assert!(matches!(parse(&[0, 0]), Err(IcoError::TooShort { len: 2 })));
    }
}
