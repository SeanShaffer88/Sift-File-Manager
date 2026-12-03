//! The command registry: the one table of things a user can ask Sift to do.
//!
//! Every way of invoking a command — a key chord, a toolbar button, a column
//! header, the palette — resolves to a [`Command`] from this table and goes
//! through the same reducer. There is no second path: a button cannot do something
//! a shortcut does differently, because neither of them *does* anything. They name
//! a command.
//!
//! Adding a command means adding a variant, which the compiler then demands be
//! given an index, which a test then demands appear in [`REGISTRY`] exactly once
//! with a unique id and no chord already taken.

use crate::input::{Chord, Key, Mods};
use crate::view::SortKey;

/// A direction of movement through the list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Motion {
    Up,
    Down,
    PageUp,
    PageDown,
    Home,
    End,
}

/// Everything the user can ask for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Command {
    GoBack,
    GoForward,
    GoUp,
    Refresh,
    EditPath,
    Open,
    /// Let Windows ask which program to open the focused file with.
    OpenWith,
    Reveal,
    /// Windows' own Properties, of the focused item or else of this folder.
    Properties,
    CopyPath,
    /// Make a folder here and start naming it.
    NewFolder,
    /// Name the focused item, in place.
    Rename,
    /// Move the selected items to the Recycle Bin.
    Delete,
    /// Put the selected items on the clipboard, to be copied where they are
    /// pasted.
    Copy,
    /// The same, to be moved there.
    Cut,
    /// Copy or move what the clipboard holds into this folder.
    Paste,
    /// Stop the file operation that is running.
    StopOperation,
    Filter,
    Palette,
    Sort(SortKey),
    ToggleHidden,
    SelectAll,
    InvertSelection,
    /// Move the keyboard focus, collapsing the selection onto it.
    Move(Motion),
    /// Move the keyboard focus, extending the selection from the anchor.
    Extend(Motion),
    Cancel,
    ToggleDiagnostics,
    Quit,
}

/// Where a key binding applies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum When {
    /// Everywhere, including while a text field has the keyboard.
    Always,
    /// Only while the file list has the keyboard. Keys that edit text — Enter,
    /// Backspace, the arrows, Ctrl+A — belong to the field when one is active.
    List,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Binding {
    pub chord: Chord,
    pub when: When,
}

const fn always(mods: Mods, key: Key) -> Binding {
    Binding { chord: Chord::new(mods, key), when: When::Always }
}

const fn list(mods: Mods, key: Key) -> Binding {
    Binding { chord: Chord::new(mods, key), when: When::List }
}

/// One row of the registry.
#[derive(Debug, Clone, Copy)]
pub struct CommandSpec {
    pub command: Command,
    /// Stable identifier, `area.verb`. Safe to persist in a keymap file.
    pub id: &'static str,
    pub title: &'static str,
    pub category: &'static str,
    pub bindings: &'static [Binding],
    /// Whether the palette lists it. Cursor movement is a command like any other
    /// but nobody looks it up by name.
    pub palette: bool,
}

const fn spec(
    command: Command,
    id: &'static str,
    title: &'static str,
    category: &'static str,
    bindings: &'static [Binding],
) -> CommandSpec {
    CommandSpec { command, id, title, category, bindings, palette: true }
}

/// Cursor movement: a command like any other, but not one anybody looks up by name.
const fn motion(
    command: Command,
    id: &'static str,
    title: &'static str,
    bindings: &'static [Binding],
) -> CommandSpec {
    CommandSpec { command, id, title, category: "Selection", bindings, palette: false }
}

/// The registry. Order is the order the palette lists commands in.
pub static REGISTRY: &[CommandSpec] = &[
    spec(Command::GoBack, "nav.back", "Back", "Navigate", &[always(Mods::ALT, Key::Left)]),
    spec(Command::GoForward, "nav.forward", "Forward", "Navigate", &[always(Mods::ALT, Key::Right)]),
    spec(
        Command::GoUp,
        "nav.up",
        "Up one level",
        "Navigate",
        &[always(Mods::ALT, Key::Up), list(Mods::NONE, Key::Backspace)],
    ),
    spec(
        Command::Refresh,
        "nav.refresh",
        "Refresh",
        "Navigate",
        &[always(Mods::NONE, Key::F(5)), always(Mods::CTRL, Key::Char('R'))],
    ),
    spec(
        Command::EditPath,
        "nav.path",
        "Edit the address",
        "Navigate",
        &[always(Mods::CTRL, Key::Char('L')), always(Mods::ALT, Key::Char('D'))],
    ),
    spec(Command::Open, "file.open", "Open", "File", &[list(Mods::NONE, Key::Enter)]),
    spec(Command::OpenWith, "file.open-with", "Open with\u{2026}", "File", &[]),
    spec(
        Command::Reveal,
        "file.reveal",
        "Show in Explorer",
        "File",
        &[always(Mods::CTRL_SHIFT, Key::Char('E'))],
    ),
    // Explorer's key for it.
    spec(Command::Properties, "file.properties", "Properties", "File", &[list(Mods::ALT, Key::Enter)]),
    spec(
        Command::CopyPath,
        "file.copy-path",
        "Copy path",
        "File",
        &[always(Mods::CTRL_SHIFT, Key::Char('C'))],
    ),
    spec(
        Command::NewFolder,
        "file.new-folder",
        "New folder",
        "File",
        &[list(Mods::CTRL_SHIFT, Key::Char('N'))],
    ),
    spec(Command::Rename, "file.rename", "Rename", "File", &[list(Mods::NONE, Key::F(2))]),
    spec(
        Command::Delete,
        "file.delete",
        "Delete to the Recycle Bin",
        "File",
        &[list(Mods::NONE, Key::Delete)],
    ),
    spec(Command::Copy, "file.copy", "Copy", "File", &[list(Mods::CTRL, Key::Char('C'))]),
    spec(Command::Cut, "file.cut", "Cut", "File", &[list(Mods::CTRL, Key::Char('X'))]),
    spec(Command::Paste, "file.paste", "Paste", "File", &[list(Mods::CTRL, Key::Char('V'))]),
    spec(Command::StopOperation, "file.stop", "Stop the operation in progress", "File", &[]),
    spec(
        Command::Filter,
        "view.filter",
        "Filter this folder",
        "View",
        &[always(Mods::CTRL, Key::Char('F'))],
    ),
    spec(
        Command::Palette,
        "view.palette",
        "Command palette",
        "View",
        &[always(Mods::CTRL, Key::Char('K')), always(Mods::CTRL_SHIFT, Key::Char('P'))],
    ),
    spec(Command::Sort(SortKey::Name), "view.sort.name", "Sort by name", "View", &[]),
    spec(Command::Sort(SortKey::Size), "view.sort.size", "Sort by size", "View", &[]),
    spec(Command::Sort(SortKey::Modified), "view.sort.modified", "Sort by date modified", "View", &[]),
    spec(Command::Sort(SortKey::Kind), "view.sort.type", "Sort by type", "View", &[]),
    spec(Command::Sort(SortKey::Tags), "view.sort.tags", "Sort by tags", "View", &[]),
    spec(
        Command::ToggleHidden,
        "view.hidden",
        "Show or hide hidden files",
        "View",
        &[always(Mods::CTRL, Key::Char('H'))],
    ),
    spec(
        Command::SelectAll,
        "select.all",
        "Select all",
        "Selection",
        &[list(Mods::CTRL, Key::Char('A'))],
    ),
    spec(
        Command::InvertSelection,
        "select.invert",
        "Invert selection",
        "Selection",
        &[always(Mods::CTRL, Key::Char('I'))],
    ),
    motion(Command::Move(Motion::Up), "move.up", "Move up", &[list(Mods::NONE, Key::Up)]),
    motion(Command::Move(Motion::Down), "move.down", "Move down", &[list(Mods::NONE, Key::Down)]),
    motion(Command::Move(Motion::PageUp), "move.page-up", "Move up a page", &[list(Mods::NONE, Key::PageUp)]),
    motion(Command::Move(Motion::PageDown), "move.page-down", "Move down a page", &[list(Mods::NONE, Key::PageDown)]),
    motion(Command::Move(Motion::Home), "move.home", "Move to the first item", &[list(Mods::NONE, Key::Home)]),
    motion(Command::Move(Motion::End), "move.end", "Move to the last item", &[list(Mods::NONE, Key::End)]),
    motion(Command::Extend(Motion::Up), "extend.up", "Extend selection up", &[list(Mods::SHIFT, Key::Up)]),
    motion(Command::Extend(Motion::Down), "extend.down", "Extend selection down", &[list(Mods::SHIFT, Key::Down)]),
    motion(Command::Extend(Motion::PageUp), "extend.page-up", "Extend selection up a page", &[list(Mods::SHIFT, Key::PageUp)]),
    motion(Command::Extend(Motion::PageDown), "extend.page-down", "Extend selection down a page", &[list(Mods::SHIFT, Key::PageDown)]),
    motion(Command::Extend(Motion::Home), "extend.home", "Extend selection to the first item", &[list(Mods::SHIFT, Key::Home)]),
    motion(Command::Extend(Motion::End), "extend.end", "Extend selection to the last item", &[list(Mods::SHIFT, Key::End)]),
    spec(Command::Cancel, "app.cancel", "Cancel", "App", &[always(Mods::NONE, Key::Escape)]),
    spec(
        Command::ToggleDiagnostics,
        "app.diagnostics",
        "Show or hide diagnostics",
        "App",
        &[always(Mods::NONE, Key::F(12)), always(Mods::CTRL_SHIFT, Key::Char('D'))],
    ),
    spec(Command::Quit, "app.quit", "Quit", "App", &[always(Mods::CTRL, Key::Char('Q'))]),
];

static UNREGISTERED: CommandSpec = CommandSpec {
    command: Command::Cancel,
    id: "unregistered",
    title: "(unregistered command)",
    category: "App",
    bindings: &[],
    palette: false,
};

const fn motion_index(m: Motion) -> usize {
    match m {
        Motion::Up => 0,
        Motion::Down => 1,
        Motion::PageUp => 2,
        Motion::PageDown => 3,
        Motion::Home => 4,
        Motion::End => 5,
    }
}

const fn sort_index(k: SortKey) -> usize {
    match k {
        SortKey::Name => 0,
        SortKey::Size => 1,
        SortKey::Modified => 2,
        SortKey::Kind => 3,
        SortKey::Tags => 4,
    }
}

impl Command {
    /// How many distinct commands exist. The exhaustive `match` in [`Command::index`]
    /// is what keeps this honest: a new variant does not compile until it has a slot.
    pub const COUNT: usize = 42;

    /// A dense index, `0..COUNT`, unique per command.
    pub const fn index(self) -> usize {
        match self {
            Command::GoBack => 0,
            Command::GoForward => 1,
            Command::GoUp => 2,
            Command::Refresh => 3,
            Command::EditPath => 4,
            Command::Open => 5,
            Command::OpenWith => 6,
            Command::Reveal => 7,
            Command::Properties => 8,
            Command::CopyPath => 9,
            Command::NewFolder => 10,
            Command::Rename => 11,
            Command::Delete => 12,
            Command::Copy => 13,
            Command::Cut => 14,
            Command::Paste => 15,
            Command::StopOperation => 16,
            Command::Filter => 17,
            Command::Palette => 18,
            Command::Sort(k) => 19 + sort_index(k),
            Command::ToggleHidden => 24,
            Command::SelectAll => 25,
            Command::InvertSelection => 26,
            Command::Move(m) => 27 + motion_index(m),
            Command::Extend(m) => 33 + motion_index(m),
            Command::Cancel => 39,
            Command::ToggleDiagnostics => 40,
            Command::Quit => 41,
        }
    }

    /// The registry row for this command.
    pub fn spec(self) -> &'static CommandSpec {
        // The registry is in index order (a test holds that), so this is a lookup.
        // If the table were ever reordered by hand the scan still finds the row,
        // and a command missing from it gets a row that says so rather than a panic
        // or somebody else's title.
        match REGISTRY.get(self.index()) {
            Some(s) if s.command == self => s,
            _ => REGISTRY.iter().find(|s| s.command == self).unwrap_or(&UNREGISTERED),
        }
    }

    pub fn title(self) -> &'static str {
        self.spec().title
    }

    /// The first chord bound to this command, for showing next to its name.
    pub fn chord(self) -> Option<Chord> {
        self.spec().bindings.first().map(|b| b.chord)
    }
}

/// The command a chord means. `in_text` is whether a text field has the keyboard.
pub fn resolve(chord: Chord, in_text: bool) -> Option<Command> {
    REGISTRY.iter().find_map(|s| {
        s.bindings
            .iter()
            .any(|b| b.chord == chord && (b.when == When::Always || !in_text))
            .then_some(s.command)
    })
}

/// Look a command up by its stable id.
pub fn by_id(id: &str) -> Option<Command> {
    REGISTRY.iter().find(|s| s.id == id).map(|s| s.command)
}

/// How well `query` (lower case) matches `text`; lower is better, `None` is no match.
fn rank(text: &str, query: &str) -> Option<u8> {
    let text = text.to_lowercase();
    if text.starts_with(query) {
        return Some(0);
    }
    if text.split([' ', '.', '-']).any(|w| w.starts_with(query)) {
        return Some(1);
    }
    if text.contains(query) {
        return Some(2);
    }
    // Subsequence: every query character appears, in order.
    let mut rest = text.chars();
    if query.chars().all(|q| rest.any(|t| t == q)) {
        return Some(3);
    }
    None
}

/// Commands matching a palette query, best first. An empty query lists them all.
pub fn search(query: &str) -> Vec<Command> {
    let query = query.trim().to_lowercase();
    let mut hits: Vec<(u8, usize, Command)> = REGISTRY
        .iter()
        .enumerate()
        .filter(|(_, s)| s.palette)
        .filter_map(|(i, s)| {
            if query.is_empty() {
                return Some((0, i, s.command));
            }
            // The title is what people type; the id is a fallback and ranks lower.
            let by_title = rank(s.title, &query);
            let by_id = rank(s.id, &query).map(|r| r + 4);
            by_title.into_iter().chain(by_id).min().map(|r| (r, i, s.command))
        })
        .collect();
    hits.sort_by_key(|&(r, i, _)| (r, i));
    hits.into_iter().map(|(_, _, c)| c).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn every_command_is_registered_exactly_once_in_index_order() {
        assert_eq!(REGISTRY.len(), Command::COUNT);
        for (i, s) in REGISTRY.iter().enumerate() {
            assert_eq!(s.command.index(), i, "{} is out of place", s.id);
            assert!(std::ptr::eq(s.command.spec(), s));
        }
    }

    #[test]
    fn ids_and_titles_are_unique_and_well_formed() {
        let mut ids = HashSet::new();
        let mut titles = HashSet::new();
        for s in REGISTRY {
            assert!(ids.insert(s.id), "duplicate id {}", s.id);
            assert!(titles.insert(s.title), "duplicate title {}", s.title);
            assert!(s.id.contains('.'), "{} should be area.verb", s.id);
            assert!(
                s.id.chars().all(|c| c.is_ascii_lowercase() || c == '.' || c == '-'),
                "{} should be lower-case ASCII",
                s.id
            );
            assert!(!s.title.is_empty() && !s.category.is_empty());
            assert_eq!(by_id(s.id), Some(s.command));
        }
        assert_eq!(by_id("no.such"), None);
    }

    #[test]
    fn no_chord_is_bound_twice() {
        let mut seen = HashSet::new();
        for s in REGISTRY {
            for b in s.bindings {
                assert!(seen.insert(b.chord), "{} is bound more than once", b.chord.label());
            }
        }
    }

    #[test]
    fn motions_are_bound_to_the_key_they_are_named_for() {
        for s in REGISTRY {
            let (m, shift) = match s.command {
                Command::Move(m) => (m, false),
                Command::Extend(m) => (m, true),
                _ => continue,
            };
            let key = match m {
                Motion::Up => Key::Up,
                Motion::Down => Key::Down,
                Motion::PageUp => Key::PageUp,
                Motion::PageDown => Key::PageDown,
                Motion::Home => Key::Home,
                Motion::End => Key::End,
            };
            let mods = if shift { Mods::SHIFT } else { Mods::NONE };
            assert_eq!(s.bindings, &[Binding { chord: Chord::new(mods, key), when: When::List }]);
            assert!(!s.palette);
        }
    }

    #[test]
    fn list_keys_stand_down_while_a_text_field_has_the_keyboard() {
        let enter = Chord::new(Mods::NONE, Key::Enter);
        assert_eq!(resolve(enter, false), Some(Command::Open));
        assert_eq!(resolve(enter, true), None, "Enter belongs to the field");
        let backspace = Chord::new(Mods::NONE, Key::Backspace);
        assert_eq!(resolve(backspace, false), Some(Command::GoUp));
        assert_eq!(resolve(backspace, true), None);
        let ctrl_a = Chord::new(Mods::CTRL, Key::Char('A'));
        assert_eq!(resolve(ctrl_a, true), None, "Ctrl+A selects the text, not the files");
        // Global chords work everywhere.
        let ctrl_k = Chord::new(Mods::CTRL, Key::Char('K'));
        assert_eq!(resolve(ctrl_k, true), Some(Command::Palette));
        assert_eq!(resolve(Chord::new(Mods::NONE, Key::Escape), true), Some(Command::Cancel));
        assert_eq!(resolve(Chord::new(Mods::CTRL, Key::Char('Z')), false), None);
    }

    #[test]
    fn the_palette_ranks_what_was_typed() {
        let all = search("");
        assert!(all.contains(&Command::GoBack));
        assert!(!all.contains(&Command::Move(Motion::Up)), "cursor keys are not listed");
        assert_eq!(search("back").first(), Some(&Command::GoBack));
        assert_eq!(search("sort by s").first(), Some(&Command::Sort(SortKey::Size)));
        // A word-start match beats a mid-word one.
        let hidden = search("hid");
        assert_eq!(hidden.first(), Some(&Command::ToggleHidden));
        // Subsequence: "cpth" is not a substring of anything but spells "Copy path".
        assert_eq!(search("cpth").first(), Some(&Command::CopyPath));
        // The id is searchable too.
        assert!(search("nav.").contains(&Command::Refresh));
        assert!(search("zzzz").is_empty());
    }

    #[test]
    fn every_listed_command_can_show_a_title_and_most_show_a_chord() {
        for c in search("") {
            assert!(!c.title().is_empty());
        }
        assert_eq!(Command::Palette.chord().map(Chord::label), Some("Ctrl+K".to_string()));
        assert_eq!(Command::Sort(SortKey::Name).chord(), None);
    }
}
