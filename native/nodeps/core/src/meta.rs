//! User-authored metadata laid over a listing: folder colours and tags.
//!
//! Colours are bound to a *path* and inherited by everything beneath it; the most
//! specific rule wins. Tags are hierarchical (`Project/Acme/Urgent` is one tag),
//! and a file carries any number of them.
//!
//! This module only answers questions. Where the data comes from — today a profile
//! the engine writes, later the native store — is not its concern.

use crate::geom::Color;
use std::collections::HashMap;
use std::path::Path;

/// A colour bound to a folder path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ColorRule {
    pub key: String,
    pub color: Color,
    /// How strongly the row background takes the colour, 0..=100.
    pub tint: u8,
}

/// One tag definition.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tag {
    pub id: u32,
    /// The full path, `/`-separated: `Project/Acme/Urgent`.
    pub path: String,
    pub color: Color,
}

impl Tag {
    /// The last segment — what a chip has room to show.
    pub fn leaf(&self) -> &str {
        self.path.rsplit('/').next().unwrap_or(&self.path)
    }
}

/// The colour that applies to a path, and where it came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FolderColor {
    pub color: Color,
    pub tint: u8,
    /// `true` when the rule is on an ancestor rather than on this exact path.
    pub inherited: bool,
}

/// Folder colours, tag definitions and tag assignments, indexed for lookup.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Metadata {
    rules: Vec<ColorRule>,
    rule_at: HashMap<String, usize>,
    tags: Vec<Tag>,
    tag_at: HashMap<u32, usize>,
    assigned: HashMap<String, Vec<u32>>,
    usage: HashMap<u32, usize>,
    fold_case: bool,
}

/// Bring a path into the form keys are compared in: forward slashes, no trailing
/// slash, and lower case when the file system does not distinguish case.
pub fn normalise_key(raw: &str, fold_case: bool) -> String {
    let mut s = raw.replace('\\', "/");
    while s.len() > 1 && s.ends_with('/') {
        s.pop();
    }
    if fold_case {
        s = s.to_lowercase();
    }
    s
}

impl Metadata {
    /// Index raw metadata. `fold_case` is `true` for case-insensitive file systems
    /// (Windows); it is a parameter rather than a `cfg` so both behaviours are
    /// tested on every platform.
    pub fn new(
        rules: Vec<ColorRule>,
        tags: Vec<Tag>,
        assigns: Vec<(String, Vec<u32>)>,
        fold_case: bool,
    ) -> Metadata {
        let rules: Vec<ColorRule> = rules
            .into_iter()
            .map(|r| ColorRule { key: normalise_key(&r.key, fold_case), ..r })
            .collect();
        let rule_at = rules.iter().enumerate().map(|(i, r)| (r.key.clone(), i)).collect();
        let tag_at = tags.iter().enumerate().map(|(i, t)| (t.id, i)).collect();
        let mut assigned: HashMap<String, Vec<u32>> = HashMap::new();
        let mut usage: HashMap<u32, usize> = HashMap::new();
        for (key, ids) in assigns {
            let slot = assigned.entry(normalise_key(&key, fold_case)).or_default();
            for id in ids {
                if !slot.contains(&id) {
                    slot.push(id);
                    *usage.entry(id).or_default() += 1;
                }
            }
        }
        Metadata { rules, rule_at, tags, tag_at, assigned, usage, fold_case }
    }

    pub fn is_empty(&self) -> bool {
        self.rules.is_empty() && self.tags.is_empty() && self.assigned.is_empty()
    }

    /// The lookup key for a path on disk.
    pub fn key_for(&self, path: &Path) -> String {
        normalise_key(&path.to_string_lossy(), self.fold_case)
    }

    /// The colour for `key`: the rule on the path itself, else the nearest
    /// ancestor's. Walking up is bounded by the depth of the path, so this costs
    /// the same in a folder of ten entries and a folder of a hundred thousand.
    pub fn folder_color(&self, key: &str) -> Option<FolderColor> {
        if self.rules.is_empty() {
            return None;
        }
        let mut at = key;
        let mut inherited = false;
        loop {
            if let Some(&i) = self.rule_at.get(at) {
                let r = &self.rules[i];
                return Some(FolderColor { color: r.color, tint: r.tint, inherited });
            }
            let cut = at.rfind('/')?;
            // "/a" has the parent "/", not "".
            at = if cut == 0 && at.len() > 1 { &at[..1] } else { &at[..cut] };
            if at.is_empty() {
                return None;
            }
            inherited = true;
        }
    }

    /// The tags assigned to exactly this path, by leaf name, without duplicates.
    pub fn tags_for(&self, key: &str) -> Vec<&Tag> {
        let Some(ids) = self.assigned.get(key) else {
            return Vec::new();
        };
        let mut out: Vec<&Tag> =
            ids.iter().filter_map(|id| self.tag_at.get(id).map(|&i| &self.tags[i])).collect();
        out.sort_by(|a, b| a.leaf().cmp(b.leaf()).then_with(|| a.id.cmp(&b.id)));
        out.dedup_by(|a, b| a.leaf() == b.leaf());
        out
    }

    pub fn tags(&self) -> &[Tag] {
        &self.tags
    }

    pub fn rules(&self) -> &[ColorRule] {
        &self.rules
    }

    /// How many paths carry the tag with this id.
    pub fn usage(&self, id: u32) -> usize {
        self.usage.get(&id).copied().unwrap_or(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tag(id: u32, path: &str) -> Tag {
        Tag { id, path: path.to_string(), color: Color::rgb(id as u8, 0, 0) }
    }

    fn rule(key: &str, tint: u8) -> ColorRule {
        ColorRule { key: key.to_string(), color: Color::rgb(1, 2, 3), tint }
    }

    #[test]
    fn the_most_specific_colour_wins_and_inheritance_is_reported() {
        let m = Metadata::new(
            vec![rule("/w/Clients", 10), rule("/w/Clients/Acme", 20)],
            vec![],
            vec![],
            false,
        );
        let own = m.folder_color("/w/Clients/Acme").expect("rule on the path itself");
        assert_eq!((own.tint, own.inherited), (20, false));
        let child = m.folder_color("/w/Clients/Acme/sow.pdf").expect("inherited");
        assert_eq!((child.tint, child.inherited), (20, true), "nearest ancestor, not the first");
        let sibling = m.folder_color("/w/Clients/Northwind/x").expect("inherited from Clients");
        assert_eq!((sibling.tint, sibling.inherited), (10, true));
        assert_eq!(m.folder_color("/w/Other"), None);
        assert_eq!(m.folder_color("/w/ClientsButNot"), None, "a prefix of a name is not an ancestor");
    }

    #[test]
    fn a_rule_on_the_root_reaches_everything() {
        let m = Metadata::new(vec![rule("/", 5)], vec![], vec![], false);
        assert_eq!(m.folder_color("/").map(|c| c.inherited), Some(false));
        assert_eq!(m.folder_color("/a").map(|c| c.inherited), Some(true));
        assert_eq!(m.folder_color("/a/b/c").map(|c| c.tint), Some(5));
    }

    #[test]
    fn keys_are_normalised_once_on_the_way_in() {
        let m = Metadata::new(vec![rule("C:\\Users\\Sean\\Work\\", 30)], vec![], vec![], true);
        let key = m.key_for(Path::new("c:/users/SEAN/work/Report.docx"));
        assert_eq!(key, "c:/users/sean/work/report.docx");
        assert_eq!(m.folder_color(&key).map(|c| c.tint), Some(30));
        // Case matters when the file system says it does.
        let strict = Metadata::new(vec![rule("/Data", 1)], vec![], vec![], false);
        assert_eq!(strict.folder_color("/data/x"), None);
    }

    #[test]
    fn tags_resolve_by_exact_path_sorted_by_leaf() {
        let m = Metadata::new(
            vec![],
            vec![tag(1, "Project"), tag(2, "Project/Acme/Urgent"), tag(3, "Reference/Deliverable")],
            vec![
                ("/w/a.md".to_string(), vec![2, 3, 2]),
                ("/w/b.md".to_string(), vec![3]),
                ("/w/c.md".to_string(), vec![99]),
            ],
            false,
        );
        let leaves: Vec<&str> = m.tags_for("/w/a.md").iter().map(|t| t.leaf()).collect();
        assert_eq!(leaves, vec!["Deliverable", "Urgent"]);
        assert!(m.tags_for("/w/a.md.bak").is_empty(), "a longer path is a different file");
        assert!(m.tags_for("/w/c.md").is_empty(), "an id with no definition is dropped");
        assert_eq!(m.usage(3), 2);
        assert_eq!(m.usage(2), 1, "a repeated id on one path counts once");
        assert_eq!(m.usage(1), 0);
    }

    #[test]
    fn two_tags_with_the_same_leaf_show_once() {
        let m = Metadata::new(
            vec![],
            vec![tag(1, "Work/Urgent"), tag(2, "Home/Urgent")],
            vec![("/x".to_string(), vec![2, 1])],
            false,
        );
        let got = m.tags_for("/x");
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].id, 1, "the lower id is kept, so the choice is stable");
    }
}
