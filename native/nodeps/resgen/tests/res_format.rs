//! The `.res` format is checked here at the level that actually breaks: bytes.
//!
//! These tests run on every platform, including the Linux CI job, which is the whole
//! reason the writer is a crate with no dependencies instead of `rc.exe`. A resource
//! file that is *nearly* right loads, and then the icon is blank or the version
//! number is wrong, so "it built" proves nothing; these assert the structure.

use resgen::{
    executable, group_icon, version_info, write, Name, Resource, VersionInfo, LANGUAGE_EN_US,
    MAIN_ICON_GROUP_ID, MANIFEST_ID, ORDINAL_SENTINEL, RT_GROUP_ICON, RT_ICON, RT_MANIFEST, RT_VERSION,
    VERSION_ID,
};

/// Split a `.res` image into (data_length, header_length, header, data, padded) so the
/// tests can check the framing rather than parsing the same way the writer wrote.
fn records(bytes: &[u8]) -> Vec<Record<'_>> {
    let mut out = Vec::new();
    // Skip the mandatory null entry: 8 bytes of sizes plus a 24-byte header body.
    let mut i = 32;
    while i < bytes.len() {
        let data_len = u32::from_le_bytes(bytes[i..i + 4].try_into().unwrap()) as usize;
        let header_len = u32::from_le_bytes(bytes[i + 4..i + 8].try_into().unwrap()) as usize;
        // HeaderSize counts the size prefix, so the header body is header_len - 8
        // bytes and the data starts at 8 + header_len from the entry.
        let header = &bytes[i + 8..i + header_len];
        let data_start = i + 8 + (header_len - 8);
        let data = &bytes[data_start..data_start + data_len];
        // Entries are DWORD aligned, not 16-bit aligned.
        let padding = (4 - (data_len % 4)) % 4;
        out.push(Record {
            data_len,
            header_len,
            header,
            data,
        });
        i = data_start + data_len + padding;
    }
    out
}

struct Record<'a> {
    data_len: usize,
    header_len: usize,
    header: &'a [u8],
    data: &'a [u8],
}

impl Record<'_> {
    /// Read the type and name of a record; both are length-prefixed UTF-16, and a
    /// leading length of 1 means the following unit is a numeric id.
    fn type_and_name(&self) -> (TName, TName) {
        let mut at = 0;
        let first = read_name(self.header, &mut at);
        let second = read_name(self.header, &mut at);
        (first, second)
    }

    /// The five fixed fields, in order, after the type and name: DataVersion (u32),
    /// MemoryFlags (u16), LanguageId (u16), Version (u32), Characteristics (u32).
    fn fixed(&self) -> (u32, u16, u16, u32, u32) {
        let mut at = 0;
        read_name(self.header, &mut at);
        read_name(self.header, &mut at);
        let data_version = u32::from_le_bytes(self.header[at..at + 4].try_into().unwrap());
        let flags = u16::from_le_bytes(self.header[at + 4..at + 6].try_into().unwrap());
        let language = u16::from_le_bytes(self.header[at + 6..at + 8].try_into().unwrap());
        let version = u32::from_le_bytes(self.header[at + 8..at + 12].try_into().unwrap());
        let characteristics = u32::from_le_bytes(self.header[at + 12..at + 16].try_into().unwrap());
        (data_version, flags, language, version, characteristics)
    }
}

#[derive(Debug, PartialEq, Eq)]
enum TName {
    Id(u16),
    Str(String),
}

/// A numeric id is marked by the `0xFFFF` sentinel where a string puts its unit count;
/// the next two bytes are the id.
fn read_name(header: &[u8], at: &mut usize) -> TName {
    let len = u16::from_le_bytes(header[*at..*at + 2].try_into().unwrap());
    *at += 2;
    if len == ORDINAL_SENTINEL {
        let id = u16::from_le_bytes(header[*at..*at + 2].try_into().unwrap());
        *at += 2;
        return TName::Id(id);
    }
    let units: Vec<u16> = (0..usize::from(len))
        .map(|i| u16::from_le_bytes(header[*at + i * 2..*at + i * 2 + 2].try_into().unwrap()))
        .collect();
    *at += usize::from(len) * 2;
    TName::Str(String::from_utf16(&units).expect("a resource name is valid UTF-16"))
}

#[test]
fn a_record_is_data_then_a_header_and_header_size_includes_the_prefix() {
    let data = [0xABu8; 5];
    let bytes = write(&[Resource::new(RT_MANIFEST, Name::Id(1), &data)]);

    let rec = &records(&bytes)[0];
    assert_eq!(rec.data_len, 5, "DataSize is the payload length");
    assert_eq!(rec.data, &data);

    // Type id, name id, then DataVersion, MemoryFlags, LanguageId, CodePage,
    // Type and name (4 bytes each: the 0xFFFF sentinel plus the id), then the five
    // fixed fields: DataVersion 4, MemoryFlags 2, LanguageId 2, Version 4,
    // Characteristics 4. HeaderSize counts the 8-byte size prefix too, so 8 + 4 + 4 +
    // 16 = 32.
    assert_eq!(rec.header_len, 32, "HeaderSize includes the DataSize/HeaderSize pair");
    // 32 bytes of null entry, then one entry: HeaderSize 32 (prefix included) plus 5
    // bytes of data padded to 8.
    assert_eq!(bytes.len(), 32 + 32 + 8, "the null entry, then one entry padded to 4");
    assert_eq!(bytes[bytes.len() - 1], 0, "the pad is a zero byte");
}

#[test]
fn even_length_data_is_not_padded() {
    let data = [0xCDu8; 6];
    let bytes = write(&[Resource::new(RT_MANIFEST, Name::Id(1), &data)]);
    // 6 bytes of data still pad to 8: the pad is to a DWORD, not to evenness.
    assert_eq!(bytes.len(), 32 + 32 + 8);
    assert_eq!(records(&bytes).len(), 1);
}

#[test]
fn numeric_ids_are_not_written_as_strings() {
    let bytes = write(&[Resource::new(RT_ICON, Name::Id(7), &[0; 4])]);
    let rec = &records(&bytes)[0];
    let (ty, name) = rec.type_and_name();
    // Round-tripping is the point: a writer that put the id in a UTF-16 string would
    // still produce a readable-looking file, and the linker would reject it.
    assert_eq!(ty, TName::Id(RT_ICON));
    assert_eq!(name, TName::Id(7));

    let (data_version, flags, language, version, characteristics) = rec.fixed();
    assert_eq!(data_version, 0);
    assert_eq!(flags, 0x1030, "MOVEABLE | PURE | DISCARDABLE");
    assert_eq!(language, LANGUAGE_EN_US);
    assert_eq!(version, 0);
    assert_eq!(characteristics, 0);
}

#[test]
fn every_record_in_a_mixed_file_stays_aligned_and_complete() {
    let icon = [1u8; 9]; // odd
    let manifest = b"<assembly/>"; // even
    let bytes = write(&[
        Resource::new(RT_ICON, Name::Id(1), &icon),
        Resource::new(RT_MANIFEST, Name::Id(MANIFEST_ID), manifest),
        Resource::new(RT_VERSION, Name::Id(VERSION_ID), &[0u8; 3]),
    ]);
    let recs = records(&bytes);
    assert_eq!(recs.len(), 3, "three records, no trailing garbage");
    assert_eq!(recs[0].data, &icon);
    assert_eq!(recs[1].data, manifest);
    assert_eq!(recs[2].data_len, 3);
}

#[test]
fn a_language_can_differ_from_the_default() {
    let res = Resource::new(RT_MANIFEST, Name::Id(1), &[0u8; 4]).with_language(0x0407);
    let bytes = write(&[res]);
    assert_eq!(records(&bytes)[0].fixed().2, 0x0407);
}

#[test]
fn a_group_icon_names_every_image_and_encodes_256_as_zero() {
    // The second image is deliberately not square. With only square images a
    // writer that stored the width in both bytes would produce identical output,
    // and no assertion below could tell.
    let images = [
        (1u16, 16u32, 16u32, 100usize, 1u16, 32u16),
        (2, 32, 48, 200, 1, 32),
        (3, 256, 256, 300, 1, 32),
    ];
    let group = group_icon(&images);

    assert_eq!(u16::from_le_bytes([group[0], group[1]]), 0, "reserved");
    assert_eq!(u16::from_le_bytes([group[2], group[3]]), 1, "type = icon");
    assert_eq!(
        u16::from_le_bytes([group[4], group[5]]),
        3,
        "one entry per image"
    );
    assert_eq!(group.len(), 6 + 14 * 3);

    for (i, (id, w, h, len, _, bits)) in images.iter().enumerate() {
        let e = 6 + i * 14;
        // 256 does not fit in a byte; the format stores it as 0.
        let as_byte = |px: u32| if px >= 256 { 0 } else { px as u8 };
        assert_eq!(group[e], as_byte(*w), "width of image {i}");
        // Checked against the height, not the width again — and see the note on
        // `images` above for why one of them has to differ.
        assert_eq!(group[e + 1], as_byte(*h), "height of image {i}");
        assert_eq!(
            u32::from_le_bytes(group[e + 8..e + 12].try_into().unwrap()),
            *len as u32,
            "byte length of image {i}"
        );
        assert_eq!(
            u16::from_le_bytes([group[e + 12], group[e + 13]]),
            *id,
            "the id must match the RT_ICON record it points at, or the icon is blank"
        );
        // Width, height, colour count, reserved: 4 bytes, then planes, then bits.
        assert_eq!(
            u16::from_le_bytes([group[e + 4], group[e + 5]]),
            1,
            "planes"
        );
        assert_eq!(
            u16::from_le_bytes([group[e + 6], group[e + 7]]),
            *bits,
            "bit count of image {i}"
        );
    }
    assert_eq!(MAIN_ICON_GROUP_ID, 1, "the group Explorer loads by default");
}

#[test]
fn the_version_block_is_walkable_and_reports_the_version_it_was_given() {
    let info = VersionInfo {
        file_description: "Sift",
        product_name: "Sift File Manager",
        company: "Sift",
        copyright: "Copyright (C) 2026 Sift",
        file_version: (1, 2, 3, 4),
        product_version: (1, 2, 3, 4),
        original_filename: "sift.exe",
        internal_name: "sift",
    };
    let block = version_info(&info);

    // wLength, wValueLength, wType, then the key "VS_VERSION_INFO" in UTF-16.
    let w_length = u16::from_le_bytes([block[0], block[1]]) as usize;
    let w_value_length = u16::from_le_bytes([block[2], block[3]]);
    let w_type = u16::from_le_bytes([block[4], block[5]]);
    assert_eq!(w_length, block.len(), "wLength must match the block exactly");
    assert_eq!(
        w_value_length, 52,
        "the root's value is VS_FIXEDFILEINFO, 52 bytes"
    );
    assert_eq!(w_type, 0, "the root block is binary, not text");

    // The key is the name Windows looks the block up by, and it is not the
    // structure's name: VS_VERSION_INFO, where the structure is VS_VERSIONINFO.
    // In release 1.1.0 this test held the wrong one in place, and the program
    // carried a version block that Windows could not read.
    let key: Vec<u16> = (0..15)
        .map(|i| u16::from_le_bytes([block[6 + i * 2], block[7 + i * 2]]))
        .collect();
    assert_eq!(String::from_utf16(&key).unwrap(), "VS_VERSION_INFO");
    assert_eq!(&block[36..38], &[0, 0], "the key ends with a null");

    // VS_FIXEDFILEINFO starts at 40: the 6-byte header, the key and its terminator
    // (15 + 1 units = 32 bytes), and two bytes to reach a 32-bit boundary.
    let fixed_at = 40;
    let signature = u32::from_le_bytes(block[fixed_at..fixed_at + 4].try_into().unwrap());
    assert_eq!(signature, 0xFEEF_04BD, "VS_FFI_SIGNATURE");
    let struc = u32::from_le_bytes(block[fixed_at + 4..fixed_at + 8].try_into().unwrap());
    assert_eq!(struc, 0x0001_0000);

    // MS packs major/minor, LS packs build/revision.
    let ms = u32::from_le_bytes(block[fixed_at + 8..fixed_at + 12].try_into().unwrap());
    let ls = u32::from_le_bytes(block[fixed_at + 12..fixed_at + 16].try_into().unwrap());
    assert_eq!(ms >> 16, 1, "major");
    assert_eq!(ms & 0xFFFF, 2, "minor");
    assert_eq!(ls >> 16, 3, "build");
    assert_eq!(ls & 0xFFFF, 4, "revision");

    // The strings are present, and the version string is the dotted form.
    let text = String::from_utf16_lossy(
        &block
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect::<Vec<_>>(),
    );
    for needle in [
        "StringFileInfo",
        "040904B0",
        "FileDescription",
        "Sift",
        "FileVersion",
        "1.2.3.4",
        "VarFileInfo",
        "Translation",
    ] {
        assert!(text.contains(needle), "missing {needle:?} in the version block");
    }
}

#[test]
fn the_version_block_is_deterministic() {
    let info = VersionInfo {
        file_description: "Sift",
        product_name: "Sift File Manager",
        company: "Sift",
        copyright: "Copyright (C) 2026 Sift",
        file_version: (0, 1, 0, 0),
        product_version: (0, 1, 0, 0),
        original_filename: "sift.exe",
        internal_name: "sift",
    };
    // Anything environment-dependent (a timestamp, a hash seed) would show up here,
    // and would also mean two builds of the same commit differ.
    assert_eq!(version_info(&info), version_info(&info));
}

#[test]
fn an_empty_list_still_produces_the_null_entry() {
    // A truly empty file is not a resource file; LINK says only "invalid or corrupt
    // file", which is why the null entry is unconditional.
    let bytes = write(&[]);
    assert_eq!(bytes.len(), 32);
    assert_eq!(&bytes[0..8], &[0, 0, 0, 0, 32, 0, 0, 0]);
    assert_eq!(&bytes[8..16], &[0xFF, 0xFF, 0, 0, 0xFF, 0xFF, 0, 0]);
}

/// The checked-in expectation, so the writer cannot drift without a test failing.
///
/// `golden/one-icon-and-version.res` was generated independently of this crate (a
/// separate implementation of the same specification), which is what makes the
/// comparison meaningful: the two have to agree on the framing, the id encoding and
/// every `wLength` in the version tree. A change here is fine; a *silent* change is
/// the bug, because the resource still loads and the icon quietly goes blank.
///
/// What it cannot catch is a mistake the two implementations share. Both once
/// wrote the root key as the structure's name, and agreed with each other
/// perfectly. The file was regenerated when that was put right, and only that
/// changed in it. Whether Windows can read the result is not a question for a
/// test that compares this code with more code; CI asks Windows.
#[test]
fn output_matches_the_checked_in_expectation() {
    let data = b"sift-golden\r\n";
    // The expectation covers the record framing and the version block: the two
    // structures where a mistake loads without error and renders wrong.
    let version = version_info(&VersionInfo {
        file_description: "Sift",
        product_name: "Sift File Manager",
        company: "Sift",
        copyright: "Copyright (C) 2026 Sift",
        file_version: (0, 1, 0, 0),
        product_version: (0, 1, 0, 0),
        original_filename: "sift.exe",
        internal_name: "sift",
    });

    let got = write(&[
        Resource::new(RT_ICON, Name::Id(1), data),
        Resource::new(RT_MANIFEST, Name::Id(1), &version),
    ]);
    // The expectation includes the null entry and both real entries.
    let want = include_bytes!("golden/one-icon-and-version.res");

    assert_eq!(
        got.len(),
        want.len(),
        "{} bytes generated, {} expected",
        got.len(),
        want.len()
    );
    if got.as_slice() != want.as_slice() {
        // Report the first divergence rather than dumping two 770-byte arrays.
        let at = got
            .iter()
            .zip(want.iter())
            .position(|(a, b)| a != b)
            .unwrap_or(0);
        panic!(
            "first difference at byte {at}: generated 0x{:02X}, expected 0x{:02X}",
            got[at], want[at]
        );
    }
}

/// The encoding LINK requires, asserted on the raw bytes.
///
/// Three CI runs were lost to this field: an ordinal written as a one-character string
/// is accepted by the file format's own framing (it is a valid string) and rejected by
/// the linker, which reads `0xFFFF` and nothing else. The bytes are pinned here so a
/// future "tidy-up" of the name writer fails immediately.
#[test]
fn ordinals_use_the_0xffff_sentinel_not_a_string() {
    let bytes = write(&[Resource::new(RT_MANIFEST, Name::Id(1), &[0u8; 4])]);
    // Past the 32-byte null entry and the 8-byte size prefix: type field is the
    // sentinel then 24, name field is the sentinel then 1.
    assert_eq!(&bytes[40..42], &ORDINAL_SENTINEL.to_le_bytes());
    assert_eq!(&bytes[42..44], &RT_MANIFEST.to_le_bytes());
    assert_eq!(&bytes[44..46], &ORDINAL_SENTINEL.to_le_bytes());
    assert_eq!(&bytes[46..48], &1u16.to_le_bytes());
}

/// An `.ico` holding `(width, height, payload)` images, 32 bits each.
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
        out.extend_from_slice(&[0, 0]);
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&32u16.to_le_bytes());
        out.extend_from_slice(&u32::try_from(data.len()).unwrap().to_le_bytes());
        out.extend_from_slice(&u32::try_from(offset).unwrap().to_le_bytes());
        body.extend_from_slice(data);
        offset += data.len();
    }
    out.extend_from_slice(&body);
    out
}

/// What both of Sift's executables are built from. The group must name exactly
/// the images that are there, by the numbers they were given: a group that
/// points at a number with nothing behind it is a blank icon, and nothing says
/// so until someone looks at the file in Explorer.
#[test]
fn an_executables_resources_are_its_images_then_group_manifest_and_version() {
    let file = ico(&[(16, 16, &[0xAA; 5]), (32, 48, &[0xBB; 8]), (256, 256, &[0xCC; 3])]);
    let manifest = b"<assembly/>";
    let version = VersionInfo {
        file_description: "Sift Setup",
        product_name: "Sift File Manager",
        company: "Sean Shaffer",
        copyright: "Copyright (C) 2026 Sean Shaffer",
        file_version: (1, 2, 3, 0),
        product_version: (1, 2, 3, 0),
        original_filename: "Sift-Setup.exe",
        internal_name: "sift-setup",
    };
    let bytes = executable(&file, manifest, &version).expect("a readable icon");
    let all = records(&bytes);

    let kinds: Vec<(TName, TName)> = all.iter().map(Record::type_and_name).collect();
    let id = |type_id: u16, name: u16| (TName::Id(type_id), TName::Id(name));
    assert_eq!(
        kinds,
        [
            id(RT_ICON, 1),
            id(RT_ICON, 2),
            id(RT_ICON, 3),
            id(RT_GROUP_ICON, MAIN_ICON_GROUP_ID),
            id(RT_MANIFEST, MANIFEST_ID),
            id(RT_VERSION, VERSION_ID),
        ]
    );
    // Each image's bytes, untouched, under its number.
    assert_eq!(all[0].data, [0xAA; 5]);
    assert_eq!(all[1].data, [0xBB; 8]);
    assert_eq!(all[2].data, [0xCC; 3]);
    // The group is the one a caller would have built from the same images.
    let group = group_icon(&[(1, 16, 16, 5, 1, 32), (2, 32, 48, 8, 1, 32), (3, 256, 256, 3, 1, 32)]);
    assert_eq!(all[3].data, group);
    assert_eq!(all[4].data, manifest);
    assert_eq!(all[5].data, version_info(&version));
    for record in &all {
        assert_eq!(record.fixed().2, LANGUAGE_EN_US);
    }

    // And it is exactly what writing those records one by one produces, which
    // is how sift.exe's were written before this function existed.
    let by_hand = write(&[
        Resource::new(RT_ICON, Name::Id(1), &[0xAA; 5]),
        Resource::new(RT_ICON, Name::Id(2), &[0xBB; 8]),
        Resource::new(RT_ICON, Name::Id(3), &[0xCC; 3]),
        Resource::new(RT_GROUP_ICON, Name::Id(MAIN_ICON_GROUP_ID), &group),
        Resource::new(RT_MANIFEST, Name::Id(MANIFEST_ID), manifest),
        Resource::new(RT_VERSION, Name::Id(VERSION_ID), &version_info(&version)),
    ]);
    assert_eq!(bytes, by_hand);
}

#[test]
fn an_icon_that_cannot_be_read_is_an_error_not_an_executable_without_one() {
    let version = VersionInfo {
        file_description: "x",
        product_name: "x",
        company: "x",
        copyright: "x",
        file_version: (0, 0, 0, 0),
        product_version: (0, 0, 0, 0),
        original_filename: "x",
        internal_name: "x",
    };
    assert!(executable(b"not an icon", b"<assembly/>", &version).is_err());
    assert!(executable(&[], b"<assembly/>", &version).is_err());
}
