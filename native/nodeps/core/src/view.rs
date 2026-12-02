//! Turning a listing into the rows the shell paints.
//!
//! The rule carried over from the web shell: **no formatting on the paint path.**
//! Every string a row shows is built once, when the listing is built — on a worker,
//! not the UI thread. Sorting and filtering afterwards only permute indices; they
//! never format, so re-sorting a hundred thousand rows does not rebuild a hundred
//! thousand strings.

use crate::entry::{Entry, Kind, Listing};
use crate::geom::Color;
use crate::meta::{FolderColor, Metadata};
use std::cmp::Ordering;
use std::path::PathBuf;
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SortKey {
    Name,
    Size,
    Modified,
    Kind,
    Tags,
}

impl SortKey {
    pub const ALL: [SortKey; 5] =
        [SortKey::Name, SortKey::Size, SortKey::Modified, SortKey::Kind, SortKey::Tags];

    pub fn label(self) -> &'static str {
        match self {
            SortKey::Name => "Name",
            SortKey::Size => "Size",
            SortKey::Modified => "Modified",
            SortKey::Kind => "Type",
            SortKey::Tags => "Tags",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sort {
    pub key: SortKey,
    pub asc: bool,
}

impl Default for Sort {
    fn default() -> Sort {
        // Explorer's default: folders first, then by name.
        Sort { key: SortKey::Name, asc: true }
    }
}

impl Sort {
    /// What a click on a column header means: the same column flips direction, a
    /// different one starts ascending.
    pub fn clicking(self, key: SortKey) -> Sort {
        if self.key == key {
            Sort { key, asc: !self.asc }
        } else {
            Sort { key, asc: true }
        }
    }
}

/// `1.4 KB`. Binary units, because a file manager's numbers should agree with the
/// operating system's, and 1024 is what Explorer uses.
pub fn format_size(v: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    if v < 1024 {
        return format!("{v} B");
    }
    let mut f = v as f64;
    let mut u = 0usize;
    while f >= 1024.0 && u + 1 < UNITS.len() {
        f /= 1024.0;
        u += 1;
    }
    // One decimal below 10, none above — the same rule as the web shell, so the
    // two never disagree by a rounding step.
    if f < 10.0 {
        format!("{:.1} {}", f, UNITS[u])
    } else {
        format!("{:.0} {}", f, UNITS[u])
    }
}

/// Relative time with the clock passed in, so it can be tested without sleeping.
pub fn format_age(now_ms: i64, then_ms: i64) -> String {
    if then_ms <= 0 {
        return String::new();
    }
    let d = now_ms - then_ms;
    let mins = d / 60_000;
    if mins < 1 {
        // Includes timestamps slightly in the future: clocks disagree.
        return "just now".to_string();
    }
    if mins < 60 {
        return format!("{mins} min ago");
    }
    let hours = mins / 60;
    if hours < 24 {
        return format!("{hours} h ago");
    }
    let days = hours / 24;
    if days < 30 {
        return format!("{days} d ago");
    }
    let months = days / 30;
    if months < 12 {
        return format!("{months} mo ago");
    }
    format!("{} y ago", months / 12)
}

/// `2026-12-01 08:29`, UTC. Days-from-civil, so there is no date dependency for
/// one line of text.
pub fn format_date(ms: i64) -> String {
    if ms <= 0 {
        return String::new();
    }
    let days = ms.div_euclid(86_400_000);
    let (y, m, d) = civil_from_days(days);
    let rem = ms.rem_euclid(86_400_000);
    let hh = rem / 3_600_000;
    let mm = (rem % 3_600_000) / 60_000;
    format!("{y:04}-{m:02}-{d:02} {hh:02}:{mm:02}")
}

/// Howard Hinnant's `civil_from_days`.
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m as u32, d as u32)
}

/// Natural order: ASCII case-insensitive, with digit runs compared as numbers, so
/// `file2` sorts before `file10`. Ties fall back to the exact bytes, which makes
/// the order total and therefore stable across runs.
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    let (ab, bb) = (a.as_bytes(), b.as_bytes());
    let (mut i, mut j) = (0usize, 0usize);
    while i < ab.len() && j < bb.len() {
        let (ca, cb) = (ab[i], bb[j]);
        if ca.is_ascii_digit() && cb.is_ascii_digit() {
            let (si, sj) = (i, j);
            while i < ab.len() && ab[i].is_ascii_digit() {
                i += 1;
            }
            while j < bb.len() && bb[j].is_ascii_digit() {
                j += 1;
            }
            let na = trim_zeros(&ab[si..i]);
            let nb = trim_zeros(&bb[sj..j]);
            // More digits is a bigger number; equal lengths compare digit by digit.
            let o = na.len().cmp(&nb.len()).then_with(|| na.cmp(nb));
            if o != Ordering::Equal {
                return o;
            }
            continue;
        }
        match ca.to_ascii_lowercase().cmp(&cb.to_ascii_lowercase()) {
            Ordering::Equal => {
                i += 1;
                j += 1;
            }
            o => return o,
        }
    }
    (ab.len() - i).cmp(&(bb.len() - j)).then_with(|| a.cmp(b))
}

fn trim_zeros(digits: &[u8]) -> &[u8] {
    let first = digits.iter().position(|d| *d != b'0').unwrap_or(digits.len());
    &digits[first..]
}

/// The columns of the details view, in order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Column {
    Name,
    Size,
    Modified,
    Kind,
    Tags,
}

impl Column {
    pub const ALL: [Column; 5] =
        [Column::Name, Column::Size, Column::Modified, Column::Kind, Column::Tags];

    pub fn sort_key(self) -> SortKey {
        match self {
            Column::Name => SortKey::Name,
            Column::Size => SortKey::Size,
            Column::Modified => SortKey::Modified,
            Column::Kind => SortKey::Kind,
            Column::Tags => SortKey::Tags,
        }
    }

    pub fn label(self) -> &'static str {
        self.sort_key().label()
    }

    /// Fraction of the row each column takes. They sum to 1; a test holds that,
    /// because a table that does not leaves a gap the paint code fills by accident.
    pub fn fraction(self) -> f32 {
        match self {
            Column::Name => 0.46,
            Column::Size => 0.10,
            Column::Modified => 0.13,
            Column::Kind => 0.09,
            Column::Tags => 0.22,
        }
    }
}

impl Column {
    /// The least width, in logical pixels, at which a column still shows what
    /// it holds. For the size, the date and the kind that is the widest thing
    /// they say with its padding and a little over: `1023 MB` is 47 wide at
    /// 100%, `59 min ago` is 60 and `Folder` is 33. A share of a narrow window
    /// comes to less, and then the layout makes it up from the tags and the
    /// name ([`crate::layout::Metrics::column`]).
    ///
    /// The name can be shortened and still be read, and has an ellipsis to say
    /// so. A size cut off at its left cannot: `118 MB` with its first digit
    /// gone is `18 MB`, which looks like a size and is the wrong one.
    pub fn min_width(self) -> f32 {
        match self {
            Column::Name => 96.0,
            Column::Size => 60.0,
            Column::Modified => 72.0,
            Column::Kind => 48.0,
            Column::Tags => 0.0,
        }
    }
}

/// How many tag chips a row shows before it says `+n`.
pub const MAX_CHIPS: usize = 2;

/// One row, fully formatted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub name: String,
    pub kind: Kind,
    pub size_text: String,
    pub age_text: String,
    pub date_text: String,
    pub kind_text: &'static str,
    /// Up to [`MAX_CHIPS`] `(leaf, colour)` pairs, alphabetical.
    pub tags: Vec<(String, Color)>,
    /// How many tags the entry carries in total, including those not shown.
    pub tag_total: usize,
    /// The folder colour in force for this path, own or inherited.
    pub folder: Option<FolderColor>,
}

impl Row {
    /// Tags that did not fit as chips.
    pub fn tag_overflow(&self) -> usize {
        self.tag_total.saturating_sub(self.tags.len())
    }
}

/// Counts of everything in the folder, listed or not, computed once per listing.
/// The status bar counts what is listed instead: see [`Listed`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Totals {
    pub dirs: usize,
    pub files: usize,
    /// Sum of the sizes that are known.
    pub bytes: u64,
    pub hidden: usize,
}

/// Counts of the rows that are listed, which is what the status bar describes.
///
/// It used to describe the folder. At the root of a system drive that read
/// "29 folders · 16 files · 9.5 GB · 35 hidden" over a list of nine folders and
/// one file of 942 KB: every number true of the folder, and none of them of
/// anything the person could see.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Listed {
    pub dirs: usize,
    pub files: usize,
    /// Sum of the sizes that are known.
    pub bytes: u64,
}

/// A listing with its rows built: immutable once made, shared by reference between
/// the UI thread and the worker that re-sorts it.
#[derive(Debug, PartialEq, Eq)]
pub struct ListingData {
    pub dir: PathBuf,
    pub entries: Vec<Entry>,
    /// Parallel to `entries`.
    pub rows: Vec<Row>,
    pub unreadable: usize,
    pub totals: Totals,
}

impl ListingData {
    /// Format every row. This is the expensive step and it runs once per listing.
    pub fn build(listing: Listing, meta: &Metadata, now_ms: i64) -> ListingData {
        let Listing { dir, entries, unreadable } = listing;
        let with_meta = !meta.is_empty();
        let mut totals = Totals::default();
        let mut rows = Vec::with_capacity(entries.len());
        for e in &entries {
            if e.is_dir() {
                totals.dirs += 1;
            } else {
                totals.files += 1;
                totals.bytes += e.size.unwrap_or(0);
            }
            if e.hidden {
                totals.hidden += 1;
            }
            let (tags, tag_total, folder) = if with_meta {
                let key = meta.key_for(&dir.join(e.os_name()));
                let all = meta.tags_for(&key);
                let shown =
                    all.iter().take(MAX_CHIPS).map(|t| (t.leaf().to_string(), t.color)).collect();
                (shown, all.len(), meta.folder_color(&key))
            } else {
                (Vec::new(), 0, None)
            };
            rows.push(Row {
                name: e.name.clone(),
                kind: e.kind,
                size_text: match (e.kind, e.size) {
                    // An em dash, never "0 B": a folder's size is not known here.
                    (Kind::Dir, _) => "\u{2014}".to_string(),
                    (_, Some(s)) => format_size(s),
                    (_, None) => String::new(),
                },
                age_text: e.modified_ms.map(|t| format_age(now_ms, t)).unwrap_or_default(),
                date_text: e.modified_ms.map(format_date).unwrap_or_default(),
                kind_text: e.kind.label(),
                tags,
                tag_total,
                folder,
            });
        }
        ListingData { dir, entries, rows, unreadable, totals }
    }
}

fn kind_rank(k: Kind) -> u8 {
    match k {
        Kind::Dir => 0,
        Kind::Code => 1,
        Kind::Doc => 2,
        Kind::Rich => 3,
        Kind::Image => 4,
        Kind::Archive => 5,
        Kind::File => 6,
        Kind::Other => 7,
    }
}

/// Case-insensitive substring test. `needle` must already be lower case.
fn name_matches(name: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return true;
    }
    if name.is_ascii() && needle.is_ascii() {
        // No allocation for the common case: slide a window over the bytes.
        let (h, n) = (name.as_bytes(), needle.as_bytes());
        return h.len() >= n.len() && h.windows(n.len()).any(|w| w.eq_ignore_ascii_case(n));
    }
    name.to_lowercase().contains(needle)
}

/// Case-insensitive prefix test. `needle` must already be lower case.
pub(crate) fn prefix_matches(name: &str, needle: &str) -> bool {
    if name.is_ascii() && needle.is_ascii() {
        let (h, n) = (name.as_bytes(), needle.as_bytes());
        return h.len() >= n.len() && h[..n.len()].eq_ignore_ascii_case(n);
    }
    name.to_lowercase().starts_with(needle)
}

/// Whether an entry called `name` would be shown under `filter`, as typed.
pub fn matches_filter(name: &str, filter: &str) -> bool {
    name_matches(name, &filter.to_lowercase())
}

/// The display order for a sort, a filter and the hidden-files switch: indices into
/// `data.entries`, and the counts of what they list. Pure, so the same function
/// serves the UI thread for small folders and a worker for large ones.
///
/// The counts are taken here, in the pass that chooses the rows. Taken when an
/// order is installed they would be a walk over a large listing on the UI thread.
pub fn compute_order(data: &ListingData, sort: Sort, filter: &str, show_hidden: bool) -> (Vec<u32>, Listed) {
    let needle = filter.to_lowercase();
    let mut order: Vec<u32> = Vec::with_capacity(data.entries.len());
    let mut listed = Listed::default();
    for (i, e) in data.entries.iter().enumerate() {
        if (show_hidden || !e.hidden) && name_matches(&e.name, &needle) {
            // A directory with more than u32::MAX entries is not a case this
            // application can meet; stop rather than wrap.
            let Ok(i) = u32::try_from(i) else { break };
            order.push(i);
            if e.is_dir() {
                listed.dirs += 1;
            } else {
                listed.files += 1;
                listed.bytes = listed.bytes.saturating_add(e.size.unwrap_or(0));
            }
        }
    }
    let entries = &data.entries;
    let rows = &data.rows;
    order.sort_by(|&a, &b| {
        let (ia, ib) = (a as usize, b as usize);
        let (ea, eb) = (&entries[ia], &entries[ib]);
        // Folders lead on every key except Type, where the kind is the key. They
        // lead in both directions: reversing a sort should not bury the folders.
        if sort.key != SortKey::Kind && ea.is_dir() != eb.is_dir() {
            return if ea.is_dir() { Ordering::Less } else { Ordering::Greater };
        }
        let by_name = || natural_cmp(&ea.name, &eb.name);
        let o = match sort.key {
            SortKey::Name => by_name(),
            SortKey::Size => ea.size.cmp(&eb.size).then_with(by_name),
            SortKey::Modified => ea.modified_ms.cmp(&eb.modified_ms).then_with(by_name),
            SortKey::Kind => kind_rank(ea.kind).cmp(&kind_rank(eb.kind)).then_with(by_name),
            SortKey::Tags => rows[ia].tag_total.cmp(&rows[ib].tag_total).then_with(by_name),
        };
        if sort.asc {
            o
        } else {
            o.reverse()
        }
    });
    (order, listed)
}

/// A listing as displayed: shared row data plus the current order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Model {
    pub data: Arc<ListingData>,
    order: Vec<u32>,
    /// Counts of the rows in `order`, made with it.
    listed: Listed,
    pub sort: Sort,
    pub filter: String,
    pub show_hidden: bool,
}

impl Model {
    /// Build rows and the initial order. Runs on a worker for real listings.
    pub fn build(
        listing: Listing,
        meta: &Metadata,
        now_ms: i64,
        sort: Sort,
        show_hidden: bool,
    ) -> Model {
        Model::build_filtered(listing, meta, now_ms, sort, "", show_hidden)
    }

    /// [`Model::build`] with a filter already on: for a folder that is being
    /// read again and should come back showing what it showed.
    pub fn build_filtered(
        listing: Listing,
        meta: &Metadata,
        now_ms: i64,
        sort: Sort,
        filter: &str,
        show_hidden: bool,
    ) -> Model {
        let data = Arc::new(ListingData::build(listing, meta, now_ms));
        let (order, listed) = compute_order(&data, sort, filter, show_hidden);
        Model { data, order, listed, sort, filter: filter.to_string(), show_hidden }
    }

    /// A model with nothing in it, for before the first listing arrives.
    pub fn empty(dir: PathBuf) -> Model {
        Model::build(
            Listing { dir, entries: Vec::new(), unreadable: 0 },
            &Metadata::default(),
            0,
            Sort::default(),
            false,
        )
    }

    /// Rows currently displayed.
    pub fn len(&self) -> usize {
        self.order.len()
    }

    pub fn is_empty(&self) -> bool {
        self.order.is_empty()
    }

    /// The index into `data.entries` of the row at display position `pos`.
    pub fn index_at(&self, pos: usize) -> Option<usize> {
        self.order.get(pos).map(|&i| i as usize)
    }

    pub fn row(&self, pos: usize) -> Option<&Row> {
        self.index_at(pos).and_then(|i| self.data.rows.get(i))
    }

    pub fn entry(&self, pos: usize) -> Option<&Entry> {
        self.index_at(pos).and_then(|i| self.data.entries.get(i))
    }

    /// The current order, as indices into `data.entries`.
    pub fn order(&self) -> &[u32] {
        &self.order
    }

    /// How many folders and files are listed, and the bytes of those files.
    pub fn listed(&self) -> Listed {
        self.listed
    }

    /// Where the entry called `name` is displayed, if it is.
    pub fn position_of_name(&self, name: &str) -> Option<usize> {
        self.order.iter().position(|&i| self.data.entries[i as usize].name == name)
    }

    /// Re-sort and re-filter in place. Cheap for small folders; large ones go
    /// through a worker and come back via [`Model::install_order`].
    pub fn reorder(&mut self, sort: Sort, filter: &str, show_hidden: bool) {
        let (order, listed) = compute_order(&self.data, sort, filter, show_hidden);
        self.install_order(order, listed, sort, filter, show_hidden);
    }

    /// Adopt an order computed elsewhere for these exact parameters, with the
    /// counts that were made with it.
    pub fn install_order(&mut self, order: Vec<u32>, listed: Listed, sort: Sort, filter: &str, show_hidden: bool) {
        self.order = order;
        self.listed = listed;
        self.sort = sort;
        if self.filter != filter {
            self.filter = filter.to_string();
        }
        self.show_hidden = show_hidden;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_796_116_545_509;

    fn listing(entries: Vec<Entry>) -> Listing {
        Listing { dir: PathBuf::from("/w"), entries, unreadable: 0 }
    }

    fn names(m: &Model) -> Vec<&str> {
        (0..m.len()).filter_map(|i| m.row(i)).map(|r| r.name.as_str()).collect()
    }

    fn sample() -> Model {
        Model::build(
            listing(vec![
                Entry::file("b.txt", Some(300), Some(NOW - 5_000)),
                Entry::dir("Zeta", Some(NOW - 9_000_000)),
                Entry::file("a10.rs", Some(20), Some(NOW - 1_000)),
                Entry::file("a2.rs", Some(4096), None),
                Entry::dir("alpha", None),
                Entry::file(".secret", Some(1), Some(NOW)),
            ]),
            &Metadata::default(),
            NOW,
            Sort::default(),
            false,
        )
    }

    #[test]
    fn sizes_are_binary() {
        assert_eq!(format_size(0), "0 B");
        assert_eq!(format_size(999), "999 B");
        assert_eq!(format_size(1024), "1.0 KB");
        assert_eq!(format_size(1536), "1.5 KB");
        assert_eq!(format_size(10 * 1024), "10 KB");
        assert_eq!(format_size(1024 * 1024), "1.0 MB");
        assert_eq!(format_size(5_368_709_120), "5.0 GB");
        assert_eq!(format_size(u64::MAX), "16777216 TB", "the last unit absorbs the rest");
    }

    #[test]
    fn age_and_date_take_the_clock_as_an_argument() {
        assert_eq!(format_age(NOW, NOW), "just now");
        assert_eq!(format_age(NOW, NOW + 30_000), "just now", "a clock ahead of ours");
        assert_eq!(format_age(NOW, NOW - 90_000), "1 min ago");
        assert_eq!(format_age(NOW, NOW - 3 * 3_600_000), "3 h ago");
        assert_eq!(format_age(NOW, NOW - 5 * 86_400_000), "5 d ago");
        assert_eq!(format_age(NOW, NOW - 45 * 86_400_000), "1 mo ago");
        assert_eq!(format_age(NOW, NOW - 800 * 86_400_000), "2 y ago");
        assert_eq!(format_age(NOW, 0), "", "unknown renders empty, not 1970");
        assert_eq!(format_date(0), "");
        // Checked against a calendar, not by running this code and pasting the answer:
        // 1_796_113_749 s is 20_788 days and 30_549 s after the epoch; 20_788 days is
        // 2026-12-01 and 30_549 s is 08:29:09.
        assert_eq!(format_date(1_796_113_749_000), "2026-12-01 08:29");
        assert_eq!(format_date(951_782_400_000), "2000-02-29 00:00", "a leap day");
        assert_eq!(format_date(1), "1970-01-01 00:00");
    }

    #[test]
    fn natural_order_compares_digit_runs_as_numbers() {
        let mut v = vec!["file10.md", "file2.md", "File1.md", "file20.md", "file02.md"];
        v.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(v, vec!["File1.md", "file02.md", "file2.md", "file10.md", "file20.md"]);
        assert_eq!(natural_cmp("a", "a"), Ordering::Equal);
        assert_eq!(natural_cmp("a", "ab"), Ordering::Less);
        assert_eq!(natural_cmp("A", "a"), Ordering::Less, "ties break on the exact bytes");
        assert_eq!(natural_cmp("x9", "x10"), Ordering::Less);
        assert_eq!(natural_cmp("x009", "x9"), Ordering::Less, "equal numbers, exact bytes decide");
        // Longer than any integer type: must not overflow or panic.
        assert_eq!(
            natural_cmp("n99999999999999999999999999999", "n100000000000000000000000000000"),
            Ordering::Less
        );
    }

    #[test]
    fn columns_cover_the_row_exactly() {
        let sum: f32 = Column::ALL.iter().map(|c| c.fraction()).sum();
        assert!((sum - 1.0).abs() < 0.001, "column fractions sum to {sum}");
    }

    #[test]
    fn folders_lead_and_hidden_entries_stay_out_by_default() {
        let m = sample();
        assert_eq!(names(&m), vec!["alpha", "Zeta", "a2.rs", "a10.rs", "b.txt"]);
        assert_eq!(m.data.totals, Totals { dirs: 2, files: 4, bytes: 4417, hidden: 1 });
    }

    #[test]
    fn what_is_listed_is_counted_apart_from_what_the_folder_holds() {
        let mut m = sample();
        // `.secret` is in the folder and not in the list: one file and one byte fewer.
        assert_eq!(m.listed(), Listed { dirs: 2, files: 3, bytes: 4416 });
        assert_eq!(m.data.totals, Totals { dirs: 2, files: 4, bytes: 4417, hidden: 1 });

        m.reorder(m.sort, "", true);
        assert_eq!(m.listed(), Listed { dirs: 2, files: 4, bytes: 4417 }, "shown, it counts");

        m.reorder(m.sort, ".rs", false);
        assert_eq!(names(&m), vec!["a2.rs", "a10.rs"]);
        assert_eq!(m.listed(), Listed { dirs: 0, files: 2, bytes: 4116 }, "a filter narrows the count with the list");

        // The order does not change what is counted.
        m.reorder(Sort { key: SortKey::Size, asc: false }, "", false);
        assert_eq!(m.listed(), Listed { dirs: 2, files: 3, bytes: 4416 });

        // An order made elsewhere arrives with its own counts.
        let (order, listed) = compute_order(&m.data, m.sort, "alpha", false);
        m.install_order(order, listed, m.sort, "alpha", false);
        assert_eq!(names(&m), vec!["alpha"]);
        assert_eq!(m.listed(), Listed { dirs: 1, files: 0, bytes: 0 });
    }

    #[test]
    fn every_sort_key_orders_and_reverses_with_folders_still_first() {
        let mut m = sample();
        m.reorder(Sort { key: SortKey::Size, asc: true }, "", false);
        assert_eq!(names(&m), vec!["alpha", "Zeta", "a10.rs", "b.txt", "a2.rs"]);
        m.reorder(Sort { key: SortKey::Size, asc: false }, "", false);
        assert_eq!(names(&m), vec!["Zeta", "alpha", "a2.rs", "b.txt", "a10.rs"]);
        m.reorder(Sort { key: SortKey::Modified, asc: true }, "", false);
        // Unknown times sort lowest; ties fall back to the name.
        assert_eq!(names(&m), vec!["alpha", "Zeta", "a2.rs", "b.txt", "a10.rs"]);
        m.reorder(Sort { key: SortKey::Kind, asc: true }, "", false);
        assert_eq!(names(&m), vec!["alpha", "Zeta", "a2.rs", "a10.rs", "b.txt"]);
        m.reorder(Sort { key: SortKey::Kind, asc: false }, "", false);
        assert_eq!(
            names(&m),
            vec!["b.txt", "a10.rs", "a2.rs", "Zeta", "alpha"],
            "by Type the kind is the key, so folders move with it"
        );
    }

    #[test]
    fn filtering_narrows_without_touching_the_data() {
        let mut m = sample();
        m.reorder(m.sort, "A", false);
        assert_eq!(names(&m), vec!["alpha", "Zeta", "a2.rs", "a10.rs"], "case-insensitive");
        m.reorder(m.sort, ".rs", false);
        assert_eq!(names(&m), vec!["a2.rs", "a10.rs"]);
        assert_eq!(m.filter, ".rs");
        m.reorder(m.sort, "no such thing", false);
        assert!(m.is_empty());
        m.reorder(m.sort, "", true);
        assert_eq!(m.len(), 6, "hidden entries appear when asked for");
        assert_eq!(m.data.entries.len(), 6);
    }

    #[test]
    fn filtering_handles_names_outside_ascii() {
        let mut m = Model::build(
            listing(vec![Entry::file("Über.txt", None, None), Entry::file("plain.txt", None, None)]),
            &Metadata::default(),
            NOW,
            Sort::default(),
            false,
        );
        m.reorder(m.sort, "ÜBER", false);
        assert_eq!(names(&m), vec!["Über.txt"]);
    }

    #[test]
    fn rows_are_formatted_once_and_a_folder_is_never_zero_bytes() {
        let m = sample();
        let alpha = m.row(0).expect("first row");
        assert_eq!(alpha.size_text, "\u{2014}");
        assert_eq!(alpha.age_text, "", "an unknown time is empty, not a guess");
        let a2 = m.row(2).expect("third row");
        assert_eq!((a2.size_text.as_str(), a2.kind_text), ("4.0 KB", "Code"));
        let b = m.row(4).expect("fifth row");
        assert_eq!(b.age_text, "just now");
        assert!(b.date_text.starts_with("2026-12-01"));
    }

    #[test]
    fn positions_map_back_to_entries() {
        let m = sample();
        assert_eq!(m.position_of_name("a10.rs"), Some(3));
        assert_eq!(m.position_of_name(".secret"), None, "not displayed, so no position");
        assert_eq!(m.entry(3).map(|e| e.name.as_str()), Some("a10.rs"));
        assert_eq!(m.index_at(3), Some(2));
        assert!(m.row(99).is_none());
        assert!(Model::empty(PathBuf::from("/")).is_empty());
    }

    #[test]
    fn metadata_reaches_the_rows() {
        use crate::meta::{ColorRule, Tag};
        let meta = Metadata::new(
            vec![ColorRule { key: "/w".into(), color: Color::rgb(70, 211, 154), tint: 20 }],
            vec![
                Tag { id: 1, path: "P/Urgent".into(), color: Color::rgb(255, 0, 0) },
                Tag { id: 2, path: "P/Archive".into(), color: Color::rgb(0, 255, 0) },
                Tag { id: 3, path: "P/Zed".into(), color: Color::rgb(0, 0, 255) },
            ],
            vec![("/w/b.txt".into(), vec![3, 1, 2])],
            false,
        );
        let mut m = Model::build(
            listing(vec![Entry::file("b.txt", Some(1), None), Entry::file("a.txt", Some(1), None)]),
            &meta,
            NOW,
            Sort::default(),
            false,
        );
        let b = m.row(1).expect("b.txt");
        let leaves: Vec<&str> = b.tags.iter().map(|(l, _)| l.as_str()).collect();
        assert_eq!(leaves, vec!["Archive", "Urgent"], "alphabetical, capped at two chips");
        assert_eq!((b.tag_total, b.tag_overflow()), (3, 1));
        assert_eq!(b.folder.map(|f| f.inherited), Some(true));
        m.reorder(Sort { key: SortKey::Tags, asc: false }, "", false);
        assert_eq!(names(&m), vec!["b.txt", "a.txt"], "most tags first when descending");
    }
}
