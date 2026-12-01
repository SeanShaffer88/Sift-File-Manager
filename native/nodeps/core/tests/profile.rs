//! The profile decoder against the fixture the Node engine wrote.
//!
//! `native/tests/fixtures/acme.bin` is produced by `tools/native-profile.mjs` from
//! the same database the web shell reads, and `acme.expect` is that tool's own
//! account of what it wrote. If the two shells ever disagree about a name, a size,
//! a colour or a tag, these fail.

use sift_core::entry::Kind;
use sift_core::geom::Color;
use sift_core::profile::{parse, Problem, SUPPORTED_VERSION};
use sift_core::view::{Model, Sort};
use std::path::Path;

const FIXTURE: &[u8] = include_bytes!("../../../tests/fixtures/acme.bin");
const EXPECT: &str = include_str!("../../../tests/fixtures/acme.expect");
const KINDS: &str = include_str!("../../../tests/fixtures/kinds.expect");

/// 2026-12-01 09:15:45 UTC, so age strings are deterministic.
const NOW: i64 = 1_796_116_545_509;

fn model() -> Model {
    let p = parse(FIXTURE).expect("fixture decodes");
    Model::build(p.listing(), &p.metadata(false), NOW, Sort::default(), false)
}

#[test]
fn the_decoder_agrees_with_the_writers_own_account_line_for_line() {
    let p = parse(FIXTURE).expect("fixture decodes");
    assert_eq!(SUPPORTED_VERSION, 1);
    let mut lines = vec![format!("version|{SUPPORTED_VERSION}"), format!("root|{}", p.root), format!("dir|{}", p.dir)];
    for e in &p.entries {
        let kind = match e.kind {
            Kind::Dir => 1,
            Kind::File => 2,
            Kind::Code => 3,
            Kind::Doc => 4,
            Kind::Rich => 5,
            Kind::Image => 6,
            Kind::Archive => 7,
            Kind::Other => 8,
        };
        lines.push(format!("entry|{}|{}|{kind}|{}|{}", e.rel, e.name, e.size, e.mtime));
    }
    for c in &p.colors {
        lines.push(format!("color|{}|{},{},{}|{}", c.key, c.color.r, c.color.g, c.color.b, c.tint));
    }
    for t in &p.tags {
        lines.push(format!("tag|{}|{}|{},{},{}", t.id, t.path, t.color.r, t.color.g, t.color.b));
    }
    for (key, ids) in &p.assigns {
        let ids: Vec<String> = ids.iter().map(|i| i.to_string()).collect();
        lines.push(format!("assign|{key}|{}", ids.join(",")));
    }
    let expected: Vec<&str> = EXPECT.lines().filter(|l| !l.trim().is_empty()).collect();
    assert_eq!(lines, expected);
}

#[test]
fn the_profile_becomes_a_listing_with_its_metadata_applied() {
    let m = model();
    assert!(m.data.dir.ends_with(Path::new("Clients/Acme")));
    let names: Vec<&str> = (0..m.len()).filter_map(|i| m.row(i)).map(|r| r.name.as_str()).collect();
    assert_eq!(names, vec!["acme-sow.pdf", "invoice-2026-11.md", "kickoff-minutes.docx", "statement-of-work.md"]);

    // Every entry sits inside a coloured folder, so every row inherits its colour.
    let green = Color::rgb(70, 211, 154);
    for i in 0..m.len() {
        let folder = m.row(i).and_then(|r| r.folder).expect("inherited folder colour");
        assert_eq!((folder.color, folder.tint, folder.inherited), (green, 20, true));
    }

    // Tags resolve by exact path: the statement of work carries two, by leaf name.
    let sow = m.row(3).expect("statement-of-work.md");
    let leaves: Vec<&str> = sow.tags.iter().map(|(l, _)| l.as_str()).collect();
    assert_eq!(leaves, vec!["Acme", "Deliverable"]);
    assert_eq!(sow.tag_total, 2);
    let pdf = m.row(0).expect("acme-sow.pdf");
    assert!(pdf.tags.is_empty(), "an untagged file shows no chips");
    assert_eq!((pdf.kind, pdf.size_text.as_str(), pdf.age_text.as_str()), (Kind::Rich, "1.1 KB", "34 min ago"));
    assert_eq!(m.row(1).map(|r| r.age_text.as_str()), Some("1 mo ago"));
}

#[test]
fn every_way_of_damaging_the_file_is_rejected_with_a_reason() {
    assert_eq!(parse(b"").map_err(|e| e.problem), Err(Problem::TooShort));
    assert_eq!(parse(b"SIFTNAT1").map_err(|e| e.problem), Err(Problem::TooShort));

    let mut bad_magic = FIXTURE.to_vec();
    bad_magic[0] = b'X';
    assert_eq!(parse(&bad_magic).map_err(|e| e.problem), Err(Problem::BadMagic));

    let mut bad_version = FIXTURE.to_vec();
    bad_version[8..12].copy_from_slice(&99u32.to_le_bytes());
    let e = parse(&bad_version).expect_err("version 99 is not readable");
    assert_eq!(e.problem, Problem::UnsupportedVersion(99));
    assert!(e.to_string().contains("regenerate"), "the message says what to do: {e}");

    // Every truncation point is an error: never a panic, never a short list.
    for cut in 0..FIXTURE.len() {
        assert!(parse(&FIXTURE[..cut]).is_err(), "truncated at {cut} must fail");
    }

    let mut trailing = FIXTURE.to_vec();
    trailing.push(0);
    assert_eq!(parse(&trailing).map_err(|e| e.problem), Err(Problem::TrailingBytes));
}

#[test]
fn an_unknown_kind_or_bad_text_is_an_error_not_a_guess() {
    // Find the first entry's kind byte: section 2 starts with a pstr name.
    let p = parse(FIXTURE).expect("fixture decodes");
    let first = p.entries[0].name.as_bytes();
    let at = FIXTURE.windows(first.len()).position(|w| w == first).expect("name is in the file");
    let mut bad_kind = FIXTURE.to_vec();
    bad_kind[at + first.len()] = 200;
    let e = parse(&bad_kind).expect_err("kind 200 is not defined");
    assert_eq!((e.section, e.problem), (2, Problem::UnknownKind(200)));

    let mut bad_text = FIXTURE.to_vec();
    bad_text[at] = 0xff;
    let e = parse(&bad_text).expect_err("0xff is not UTF-8");
    assert_eq!((e.section, e.problem), (2, Problem::InvalidUtf8));
}

#[test]
fn flipping_any_single_byte_never_panics() {
    // Not every flip is detectable — a changed size is just a different size —
    // but none may crash the decoder or make it read out of bounds.
    for i in 0..FIXTURE.len() {
        let mut b = FIXTURE.to_vec();
        b[i] ^= 0xff;
        let _ = parse(&b);
    }
}

#[test]
fn an_unknown_section_is_skipped_whole() {
    // Append a section of a type this build has never heard of and bump the count.
    let mut b = FIXTURE.to_vec();
    let count = u32::from_le_bytes([b[12], b[13], b[14], b[15]]);
    b[12..16].copy_from_slice(&(count + 1).to_le_bytes());
    b.extend_from_slice(&777u32.to_le_bytes());
    b.extend_from_slice(&3u32.to_le_bytes());
    b.extend_from_slice(b"abc");
    assert_eq!(parse(&b), parse(FIXTURE), "a newer writer's extra section changes nothing");
}

#[test]
fn extension_kinds_match_the_engines_table() {
    // `kinds.expect` is written from the generator's table by `npm test`. This is
    // the other half: the Rust classifier must agree with every line of it.
    let mut checked = 0;
    for line in KINDS.lines().filter(|l| !l.trim().is_empty() && !l.starts_with('#')) {
        let (ext, kind) = line.split_once('=').expect("ext=kind");
        assert_eq!(Kind::of_file(&format!("name.{ext}")).name(), kind, "extension .{ext}");
        checked += 1;
    }
    assert!(checked > 60, "the table has {checked} lines; it should cover every extension");
}
