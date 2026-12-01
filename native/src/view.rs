//! Turning a profile into the rows the shell paints.
//!
//! The rule from the web shell carries over unchanged: **no formatting on the
//! paint path.** Every string a row shows is built once, when the listing is
//! (re)built off the UI thread; the paint loop only copies references into the
//! layout. That is what keeps a 100k-row folder inside the frame budget, and it
//! is the same mistake the web shell made once with lazy `stat` and paid 12 ms
//! p99 for.

use crate::profile::{ColorRule, Kind, OwnedEntry, ProfileRef, Rgb, Tag};
use std::collections::HashMap;

/// Row background in the dark theme; tinting blends toward it.
pub const SURFACE: Rgb = Rgb::new(0x18, 0x1b, 0x22);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortKey {
    Name,
    Size,
    Modified,
    Kind,
    Tags,
}

impl SortKey {
    pub fn label(self) -> &'static str {
        match self {
            SortKey::Name => "Name",
            SortKey::Size => "Size",
            SortKey::Modified => "Modified",
            SortKey::Kind => "Type",
            SortKey::Tags => "Tags",
        }
    }
    pub const ALL: [SortKey; 5] = [SortKey::Name, SortKey::Size, SortKey::Modified, SortKey::Kind, SortKey::Tags];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sort {
    pub key: SortKey,
    pub asc: bool,
}

impl Default for Sort {
    fn default() -> Sort {
        // Explorer's default, and the web shell's: folders first, then name.
        Sort { key: SortKey::Name, asc: true }
    }
}

impl Sort {
    pub fn clicking(self, key: SortKey) -> Sort {
        if self.key == key {
            Sort { key, asc: !self.asc }
        } else {
            Sort { key, asc: true }
        }
    }
}

/// `1.4 KB`. Binary units because a file manager's numbers should agree with
/// what the OS reports, and 1024 is what Explorer uses.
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
    // One decimal below 10, none above: the same rule the web shell uses, so the
    // two shells never disagree by a rounding step.
    if f < 10.0 {
        format!("{:.1} {}", f, UNITS[u])
    } else {
        format!("{:.0} {}", f, UNITS[u])
    }
}

/// Pure, clock-injected relative time so it can be tested without sleeping.
pub fn format_age(now_ms: i64, then_ms: i64) -> String {
    if then_ms <= 0 {
        return String::new();
    }
    let d = now_ms - then_ms;
    if d < 0 {
        return "just now".to_string();
    }
    let mins = d / 60_000;
    if mins < 1 {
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

/// Calendar date for the tooltip. Days-from-civil, so no chrono dependency for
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

/// Howard Hinnant's civil_from_days, the standard branch-free conversion.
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Column {
    Name,
    Size,
    Modified,
    Kind,
    Tags,
}

impl Column {
    pub const ALL: [Column; 5] = [Column::Name, Column::Size, Column::Modified, Column::Kind, Column::Tags];

    pub fn sort_key(self) -> Option<SortKey> {
        match self {
            Column::Name => Some(SortKey::Name),
            Column::Size => Some(SortKey::Size),
            Column::Modified => Some(SortKey::Modified),
            Column::Kind => Some(SortKey::Kind),
            Column::Tags => Some(SortKey::Tags),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Column::Name => "Name",
            Column::Size => "Size",
            Column::Modified => "Modified",
            Column::Kind => "Type",
            Column::Tags => "Tags",
        }
    }

    /// Fractions of the row width. Chosen so the name column survives at the
    /// 720 px minimum window width without the tags column collapsing to nothing.
    pub fn fraction(self) -> f32 {
        match self {
            Column::Name => 0.46,
            Column::Size => 0.10,
            Column::Modified => 0.13,
            Column::Kind => 0.09,
            Column::Tags => 0.22,
        }
    }

    pub fn numeric(self) -> bool {
        matches!(self, Column::Size)
    }
}

/// One painted row, fully formatted. `tags` holds `(label, colour)` pairs; at
/// most two are shown plus a `+n` overflow chip.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub index: usize,
    pub name: String,
    pub kind: Kind,
    pub size_text: String,
    pub age_text: String,
    pub date_text: String,
    pub kind_text: &'static str,
    pub tags: Vec<(String, Rgb)>,
    pub tag_overflow: usize,
    /// Row background after folder-colour inheritance; `None` means SURFACE.
    pub tint: Option<Rgb>,
    /// Set when the folder colour came from an ancestor rather than this exact
    /// path — the native shell shows the inherited case with a dotted swatch so
    /// "why is this folder purple?" has an answer on screen.
    pub tint_inherited: bool,
}

impl Row {
    pub fn glyph(&self) -> char {
        self.kind.glyph()
    }
}

pub struct Model {
    pub profile: ProfileVecsClone,
    pub rows: Vec<Row>,
    pub sort: Sort,
    pub filter: String,
    /// Indices into `profile.entries`, in display order.
    pub order: Vec<usize>,
    pub now_ms: i64,
}

impl OwnedEntry {
    /// Mirrors `profile::Entry::size_known`: `None` for directories and for
    /// entries whose size could not be read. Repeating it here rather than
    /// converting through a borrowed `Entry` keeps the rebuild allocation-free.
    pub fn size_known(&self) -> Option<u64> {
        if self.kind == Kind::Dir || self.size < 0 {
            None
        } else {
            Some(self.size as u64)
        }
    }
}

/// The subset of the profile the model needs, owned so the model survives the
/// mmap being dropped between refreshes.
#[derive(Debug, Clone, Default)]
pub struct ProfileVecsClone {
    pub root: String,
    pub dir: String,
    pub entries: Vec<crate::profile::OwnedEntry>,
    pub colors: Vec<ColorRule>,
    pub tags: Vec<Tag>,
    pub assigns: Vec<(String, Vec<u32>)>,
}

impl From<crate::profile::ProfileVecs> for ProfileVecsClone {
    fn from(p: crate::profile::ProfileVecs) -> Self {
        ProfileVecsClone {
            root: p.root,
            dir: p.dir,
            entries: p.entries,
            colors: p.colors,
            tags: p.tags,
            assigns: p.assigns,
        }
    }
}

/// Exposed because the ordering rule is worth testing directly, not just
/// through a sort whose other inputs can mask it.
pub fn natural_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    // ASCII lowercase fold plus digit runs compared numerically: "file2" before
    // "file10", the single most-noticed ordering bug in any file list.
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    let (mut i, mut j) = (0usize, 0usize);
    while i < ab.len() && j < bb.len() {
        let (ca, cb) = (ab[i], bb[j]);
        if ca.is_ascii_digit() && cb.is_ascii_digit() {
            let si = i;
            let sj = j;
            while i < ab.len() && ab[i].is_ascii_digit() {
                i += 1;
            }
            while j < bb.len() && bb[j].is_ascii_digit() {
                j += 1;
            }
            let na = std::str::from_utf8(&ab[si..i]).unwrap_or("0").trim_start_matches('0');
            let nb = std::str::from_utf8(&bb[sj..j]).unwrap_or("0").trim_start_matches('0');
            let o = na.len().cmp(&nb.len()).then_with(|| na.cmp(nb));
            if o != std::cmp::Ordering::Equal {
                return o;
            }
            continue;
        }
        let la = ca.to_ascii_lowercase();
        let lb = cb.to_ascii_lowercase();
        match la.cmp(&lb) {
            std::cmp::Ordering::Equal => {
                i += 1;
                j += 1;
            }
            o => return o,
        }
    }
    ab.len().cmp(&bb.len()).then_with(|| a.cmp(b))
}

impl Model {
    pub fn build(mut p: ProfileVecsClone, now_ms: i64) -> Model {
        let mut m = Model {
            sort: Sort::default(),
            filter: String::new(),
            order: Vec::new(),
            rows: Vec::new(),
            profile: ProfileVecsClone::default(),
            now_ms,
        };
        std::mem::swap(&mut m.profile, &mut p);
        m.rebuild_order();
        m
    }

    fn tag_lookup(&self) -> HashMap<u32, &Tag> {
        self.profile.tags.iter().map(|t| (t.id, t)).collect()
    }

    fn tags_for(&self, rel: &str, lookup: &HashMap<u32, &Tag>) -> Vec<(String, Rgb)> {
        // Assignment keys are absolute path_keys from the generator, so match on
        // the tail: entries carry the root-relative path.
        let suffix = rel.trim_start_matches('/');
        let mut out = Vec::new();
        for (key, ids) in &self.profile.assigns {
            if !key.ends_with(suffix) {
                continue;
            }
            for id in ids {
                if let Some(t) = lookup.get(id) {
                    // Show only the leaf segment: "Urgent", not
                    // "Project/Acme/Urgent" — the chip is 22 px tall.
                    let leaf = t.path.rsplit('/').next().unwrap_or(&t.path);
                    out.push((leaf.to_string(), t.rgb));
                }
            }
        }
        // Alphabetical, then unique: two tags can share a leaf name, and the row
        // has room for two chips total.
        out.sort_by(|a, b| a.0.cmp(&b.0));
        out.dedup_by(|a, b| a.0 == b.0);
        out
    }

    fn tint_for(&self, rel: &str) -> (Option<Rgb>, bool) {
        let suffix = rel.trim_start_matches('/');
        let mut best: Option<&ColorRule> = None;
        for c in &self.profile.colors {
            let key = c.key.trim_end_matches('/');
            // Exact hit wins; otherwise the longest ancestor prefix.
            let hit = key.ends_with(suffix)
                || key.ends_with(&format!("/{suffix}"))
                || suffix.starts_with(key.rsplit('/').next().unwrap_or(""));
            if !hit {
                continue;
            }
            let inherited = !key.ends_with(suffix);
            match best {
                None => best = Some(c),
                Some(b) => {
                    if key.len() > b.key.len() && !inherited {
                        best = Some(c);
                    }
                }
            }
        }
        match best {
            None => (None, false),
            Some(c) => {
                let inherited = !c.key.ends_with(suffix);
                (Some(c.rgb.tint(SURFACE, c.tint)), inherited)
            }
        }
    }

    /// Recompute display order for the current sort and filter. Cheap enough to
    /// run on the UI thread for a few thousand rows; for larger listings the
    /// shell calls it from `spawn_blocking` and swaps the result in.
    pub fn rebuild_order(&mut self) {
        let needle = self.filter.to_lowercase();
        let lookup = self.tag_lookup();
        let mut order: Vec<usize> = (0..self.profile.entries.len())
            .filter(|&i| {
                if needle.is_empty() {
                    return true;
                }
                let e = &self.profile.entries[i];
                e.name.to_lowercase().contains(&needle) || e.rel.to_lowercase().contains(&needle)
            })
            .collect();

        let entries = &self.profile.entries;
        let key = self.sort.key;
        let asc = self.sort.asc;
        order.sort_by(|&a, &b| {
            let (ea, eb) = (&entries[a], &entries[b]);
            // Folders always lead regardless of key — except when sorting by
            // Type, where the kind *is* the thing being sorted.
            if key != SortKey::Kind {
                let ad = ea.kind == Kind::Dir;
                let bd = eb.kind == Kind::Dir;
                if ad != bd {
                    return if ad { std::cmp::Ordering::Less } else { std::cmp::Ordering::Greater };
                }
            }
            let o = match key {
                SortKey::Name => natural_cmp(&ea.name, &eb.name),
                SortKey::Size => ea.size.cmp(&eb.size),
                SortKey::Modified => ea.mtime.cmp(&eb.mtime),
                SortKey::Kind => {
                    let (ka, kb) = (kind_rank(ea.kind), kind_rank(eb.kind));
                    ka.cmp(&kb).then_with(|| natural_cmp(&ea.name, &eb.name))
                }
                SortKey::Tags => {
                    let ta = self.tags_for(&ea.rel, &lookup);
                    let tb = self.tags_for(&eb.rel, &lookup);
                    ta.len().cmp(&tb.len()).then_with(|| natural_cmp(&ea.name, &eb.name))
                }
            };
            if asc {
                o
            } else {
                o.reverse()
            }
        });

        self.rows = order
            .iter()
            .enumerate()
            .map(|(idx, &i)| {
                let e = &self.profile.entries[i];
                let mut tags = self.tags_for(&e.rel, &lookup);
                let overflow = tags.len().saturating_sub(2);
                tags.truncate(2);
                let (tint, tint_inherited) = self.tint_for(&e.rel);
                Row {
                    index: idx,
                    name: e.name.clone(),
                    kind: e.kind,
                    size_text: match (e.kind, e.size_known()) {
                        (Kind::Dir, _) => "\u{2014}".to_string(), // em dash, not "0 B"
                        (_, Some(s)) => format_size(s),
                        (_, None) => String::new(),
                    },
                    age_text: format_age(self.now_ms, e.mtime),
                    date_text: format_date(e.mtime),
                    kind_text: e.kind.label(),
                    tags,
                    tag_overflow: overflow,
                    tint,
                    tint_inherited,
                }
            })
            .collect();
        self.order = order;
    }

    pub fn set_sort(&mut self, key: SortKey) {
        self.sort = self.sort.clicking(key);
        self.rebuild_order();
    }

    pub fn set_filter(&mut self, f: &str) {
        if self.filter != f {
            self.filter = f.to_string();
            self.rebuild_order();
        }
    }

    /// Aggregate counts for the status bar. Computed on rebuild, not per frame.
    pub fn counts(&self) -> (usize, usize, u64) {
        let dirs = self.profile.entries.iter().filter(|e| e.kind == Kind::Dir).count();
        let files = self.profile.entries.len() - dirs;
        let total = self.profile.entries.iter().filter_map(|e| e.size_known()).sum();
        (dirs, files, total)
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

/// Convenience for tests and the bin: build a model straight from bytes.
pub fn model_from_bytes(buf: &[u8], now_ms: i64) -> Result<Model, crate::profile::FormatError> {
    let p = crate::profile::parse(buf)?;
    // The borrowed view must agree with the owned one; if these ever diverge the
    // UI would paint a different listing than the tests describe.
    debug_assert_eq!(ProfileRef::new(&p).entries().count(), p.entries.len());
    Ok(Model::build(p.into(), now_ms))
}
