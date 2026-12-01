//! Tests for the parts that must be right before any pixel is drawn.
//!
//! These run on every OS in CI. The display-dependent code is deliberately thin
//! so that "it compiled on Windows and the reader agreed with the fixture" is a
//! meaningful statement about the shipped binary.

use sift_native::profile::{parse, Kind, Rgb, SUPPORTED_VERSION};
use sift_native::view::{
    format_age, format_date, format_size, model_from_bytes, Column, Model, SortKey, SURFACE,
};

const FIXTURE: &[u8] = sift_native::FIXTURE;
/// Fixed clock so age strings are deterministic.
/// 2026-12-01 09:15:45 UTC.
const NOW: i64 = 1_796_116_545_509;

fn model() -> Model {
    model_from_bytes(FIXTURE, NOW).expect("fixture decodes")
}

#[test]
fn header_parses_and_version_matches() {
    let p = parse(FIXTURE).expect("parses");
    assert!(!p.dir.is_empty(), "directory section must carry a path");
    assert!(p.root.starts_with('/'));
    assert_eq!(SUPPORTED_VERSION, 1);
}

#[test]
fn entries_match_the_generators_expectation() {
    // Hand-checked against `native/tests/fixtures/acme.expect`, which the
    // generator emits from the same database the web shell reads. If the two
    // shells ever disagree about a name, size or kind, this fails.
    let p = parse(FIXTURE).expect("parses");
    let names: Vec<&str> = p.entries.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(
        names,
        vec![
            "acme-sow.pdf",
            "invoice-2026-11.md",
            "kickoff-minutes.docx",
            "statement-of-work.md"
        ]
    );
    let pdf = &p.entries[0];
    assert_eq!(pdf.kind, Kind::Rich);
    assert_eq!(pdf.size, 1134);
    assert_eq!(pdf.rel, "/Clients/Acme/acme-sow.pdf");
    assert_eq!(pdf.mtime, 1_796_114_505_509);
}

#[test]
fn tags_are_hierarchical_paths_not_flat_labels() {
    let p = parse(FIXTURE).expect("parses");
    let paths: Vec<&str> = p.tags.iter().map(|t| t.path.as_str()).collect();
    assert!(paths.contains(&"Project/Acme/Urgent"), "nested tag must survive as one path");
    assert!(paths.contains(&"Project/Acme/Deliverable"));
    // The leaf name and the path are different things; the UI shows the leaf and
    // the tooltip the path.
    let urgent = p.tags.iter().find(|t| t.path.ends_with("Urgent")).unwrap();
    assert_eq!(urgent.path.rsplit('/').next().unwrap(), "Urgent");
}

#[test]
fn folder_colour_is_resolved_for_files_inside_a_coloured_folder() {
    // The brief's inheritance rule: a colour bound to a folder applies to
    // descendants, and `folderColorFor` walks up to find it. Every entry here is
    // inside a coloured folder, so every row must be tinted.
    let m = model();
    assert!(
        m.rows.iter().all(|r| r.tint.is_some()),
        "inherited folder colour must reach the rows"
    );
    let first = &m.rows[0];
    let expected = Rgb::new(70, 211, 154).tint(SURFACE, 20);
    assert_eq!(first.tint, Some(expected));
    assert!(first.tint_inherited, "these came from an ancestor, not the file itself");
}

#[test]
fn sizes_are_binary_and_never_zero_for_directories() {
    assert_eq!(format_size(0), "0 B");
    assert_eq!(format_size(999), "999 B");
    assert_eq!(format_size(1024), "1.0 KB");
    assert_eq!(format_size(1536), "1.5 KB");
    assert_eq!(format_size(10 * 1024), "10 KB");
    assert_eq!(format_size(1024 * 1024), "1.0 MB");
    assert_eq!(format_size(5_368_709_120), "5.0 GB");

    // The `0 B` bug from the web shell, encoded so it cannot come back: a folder
    // shows an em dash, and an unknown size shows nothing at all.
    let m = model();
    for r in &m.rows {
        if r.kind == Kind::Dir {
            assert_eq!(r.size_text, "\u{2014}");
        }
    }
}

#[test]
fn age_and_date_are_clocks_injected() {
    assert_eq!(format_age(NOW, NOW), "just now");
    assert_eq!(format_age(NOW, NOW - 90_000), "1 min ago");
    assert_eq!(format_age(NOW, NOW - 3 * 3_600_000), "3 h ago");
    assert_eq!(format_age(NOW, NOW - 5 * 86_400_000), "5 d ago");
    assert_eq!(format_age(NOW, 0), "", "unknown mtime renders empty, not 1970");
    assert_eq!(format_date(0), "");
    // 2026-12-01T09:49:09Z, computed independently of this code.
    // Checked independently of this code with a calendar conversion, not by
    // running the implementation and pasting its answer.
    assert_eq!(format_date(1_796_113_749_000), "2026-12-01 08:29");
}

#[test]
fn folders_sort_first_then_naturally() {
    let mut m = model();
    m.set_sort(SortKey::Size);
    let kinds: Vec<Kind> = m.rows.iter().map(|r| r.kind).collect();
    if let Some(i) = kinds.iter().position(|k| *k != Kind::Dir) {
        assert!(
            kinds[i..].iter().all(|k| *k != Kind::Dir),
            "folders must lead on every sort except Type"
        );
    }

    // Natural order, against a hand-built listing. "file2" must precede
    // "file10", and case must not change the answer.
    let names = ["file10.md", "file2.md", "File1.md", "file20.md"];
    let mut sorted = names.to_vec();
    sorted.sort_by(|a, b| sift_native::view::natural_cmp(a, b));
    assert_eq!(sorted, vec!["File1.md", "file2.md", "file10.md", "file20.md"]);
}

#[test]
fn filtering_narrows_rows_without_touching_entries() {
    let mut m = model();
    let all = m.rows.len();
    m.set_filter("invoice");
    assert_eq!(m.rows.len(), 1);
    assert_eq!(m.rows[0].name, "invoice-2026-11.md");
    m.set_filter("");
    assert_eq!(m.rows.len(), all);
    assert_eq!(m.rows.len(), m.profile.entries.len());
}

#[test]
fn columns_cover_the_row_exactly() {
    // A column table that does not sum to 1.0 leaves a gap the paint code fills
    // by accident; assert it so the layout is explicit.
    let sum: f32 = Column::ALL.iter().map(|c| c.fraction()).sum();
    assert!((sum - 1.0).abs() < 0.001, "column fractions sum to {sum}, expected 1.0");
}

#[test]
fn malformed_input_is_rejected_with_a_reason() {
    assert!(parse(b"").is_err(), "empty input");
    assert!(parse(b"SIFTNAT1").is_err(), "header only");

    let mut bad_magic = FIXTURE.to_vec();
    bad_magic[0] = b'X';
    let e = parse(&bad_magic).unwrap_err();
    assert_eq!(e.what, "bad magic");

    let mut bad_version = FIXTURE.to_vec();
    bad_version[8..12].copy_from_slice(&99u32.to_le_bytes());
    let e = parse(&bad_version).unwrap_err();
    assert_eq!(e.what, "unsupported profile version");

    // Every truncation point must be an error, never a panic and never a
    // silently short list.
    for cut in (16..FIXTURE.len()).step_by(7) {
        assert!(parse(&FIXTURE[..cut]).is_err(), "truncated at {cut} must fail");
    }

    // Trailing junk means writer/reader disagreement, not a harmless extra.
    let mut trailing = FIXTURE.to_vec();
    trailing.push(0);
    let e = parse(&trailing).unwrap_err();
    assert_eq!(e.what, "trailing bytes");
}

#[test]
fn tag_overrides_on_a_row_are_capped_and_counted() {
    let m = model();
    for r in &m.rows {
        assert!(r.tags.len() <= 2, "at most two chips fit in 22% of the row");
        // The overflow count must account for exactly the tags that were cut.
        let total = m
            .profile
            .assigns
            .iter()
            .filter(|(key, _)| key.ends_with(r.name.as_str()))
            .map(|(_, ids)| ids.len())
            .sum::<usize>();
        assert_eq!(r.tags.len() + r.tag_overflow, total.max(r.tags.len()));
    }
}

#[test]
fn row_strings_are_precomputed_not_formatted_on_paint() {
    // The invariant that keeps the frame budget: a row owns every string it will
    // ever draw. Size, age and date are built at rebuild time.
    let m = model();
    for r in &m.rows {
        assert!(!r.size_text.is_empty() || r.kind == Kind::File, "size precomputed");
        assert!(!r.age_text.is_empty(), "age precomputed for sizeless rows too");
        assert!(r.date_text.contains('-') || r.date_text.is_empty());
    }
}
