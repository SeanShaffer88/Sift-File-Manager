//! A single-line text field: the address bar, the filter box, the palette input.
//!
//! Sift draws its own interface, so it owns its own text editing. This is the
//! model only — a string, a cursor and a selection — which is why it can be tested
//! by pressing keys at it. Positions are byte offsets that always sit on a
//! character boundary; nothing here can split a UTF-8 sequence.
//!
//! Known limit: movement is per `char`, not per grapheme cluster, so the cursor
//! can stop between a base letter and a combining mark.

use crate::input::{Key, Mods};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TextField {
    text: String,
    cursor: usize,
    /// The other end of the selection; equal to `cursor` when nothing is selected.
    anchor: usize,
}

fn is_separator(c: char) -> bool {
    c.is_whitespace() || matches!(c, '/' | '\\' | '.' | '-' | '_')
}

impl TextField {
    /// A field holding `text`, cursor at the end.
    pub fn new(text: &str) -> TextField {
        TextField { text: text.to_string(), cursor: text.len(), anchor: text.len() }
    }

    /// A field holding `text` with all of it selected, so typing replaces it —
    /// what an address bar does when it takes focus.
    pub fn selected(text: &str) -> TextField {
        TextField { text: text.to_string(), cursor: text.len(), anchor: 0 }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    pub fn cursor(&self) -> usize {
        self.cursor
    }

    /// The selected byte range, if any, as `(start, end)`.
    pub fn selection(&self) -> Option<(usize, usize)> {
        if self.anchor == self.cursor {
            None
        } else {
            Some((self.anchor.min(self.cursor), self.anchor.max(self.cursor)))
        }
    }

    fn delete_selection(&mut self) -> bool {
        let Some((a, b)) = self.selection() else {
            return false;
        };
        self.text.replace_range(a..b, "");
        self.cursor = a;
        self.anchor = a;
        true
    }

    fn prev_boundary(&self, from: usize) -> usize {
        self.text[..from].char_indices().next_back().map(|(i, _)| i).unwrap_or(0)
    }

    fn next_boundary(&self, from: usize) -> usize {
        self.text[from..].chars().next().map(|c| from + c.len_utf8()).unwrap_or(from)
    }

    /// The start of the word before `from`: skip separators, then skip the word.
    fn prev_word(&self, from: usize) -> usize {
        let mut at = from;
        let mut seen_word = false;
        for (i, c) in self.text[..from].char_indices().rev() {
            if is_separator(c) {
                if seen_word {
                    break;
                }
            } else {
                seen_word = true;
            }
            at = i;
        }
        at
    }

    /// The end of the word after `from`.
    fn next_word(&self, from: usize) -> usize {
        let mut at = from;
        let mut seen_word = false;
        for (i, c) in self.text[from..].char_indices() {
            if is_separator(c) {
                if seen_word {
                    break;
                }
            } else {
                seen_word = true;
            }
            at = from + i + c.len_utf8();
        }
        at
    }

    fn place(&mut self, at: usize, extend: bool) {
        self.cursor = at;
        if !extend {
            self.anchor = at;
        }
    }

    /// Insert text at the cursor, replacing the selection. Control characters are
    /// dropped: a pasted path with a trailing newline is still a path.
    pub fn insert(&mut self, s: &str) {
        let clean: String = s.chars().filter(|c| !c.is_control()).collect();
        if clean.is_empty() && self.selection().is_none() {
            return;
        }
        self.delete_selection();
        self.text.insert_str(self.cursor, &clean);
        self.cursor += clean.len();
        self.anchor = self.cursor;
    }

    /// Replace the whole content and put the cursor at the end.
    pub fn set(&mut self, text: &str) {
        *self = TextField::new(text);
    }

    pub fn select_all(&mut self) {
        self.anchor = 0;
        self.cursor = self.text.len();
    }

    /// Select the bytes from `from` to `to`, leaving the cursor at `to`. Both
    /// are brought back inside the text and onto character boundaries.
    pub fn select(&mut self, from: usize, to: usize) {
        let snap = |mut at: usize| {
            at = at.min(self.text.len());
            while !self.text.is_char_boundary(at) {
                at -= 1;
            }
            at
        };
        (self.anchor, self.cursor) = (snap(from), snap(to));
    }

    /// Apply an editing key. Returns whether the key was an editing key at all,
    /// so the caller knows whether to look for a command instead.
    pub fn key(&mut self, key: Key, mods: Mods) -> bool {
        if mods.alt {
            return false;
        }
        match key {
            Key::Left | Key::Right => {
                let collapse = !mods.shift && self.selection().is_some();
                let at = if collapse {
                    // Collapsing a selection goes to its edge, not one further.
                    let (a, b) = self.selection().unwrap_or((self.cursor, self.cursor));
                    if key == Key::Left {
                        a
                    } else {
                        b
                    }
                } else if key == Key::Left {
                    if mods.ctrl {
                        self.prev_word(self.cursor)
                    } else {
                        self.prev_boundary(self.cursor)
                    }
                } else if mods.ctrl {
                    self.next_word(self.cursor)
                } else {
                    self.next_boundary(self.cursor)
                };
                self.place(at, mods.shift);
                true
            }
            Key::Home => {
                self.place(0, mods.shift);
                true
            }
            Key::End => {
                self.place(self.text.len(), mods.shift);
                true
            }
            Key::Backspace => {
                if !self.delete_selection() {
                    let from = if mods.ctrl {
                        self.prev_word(self.cursor)
                    } else {
                        self.prev_boundary(self.cursor)
                    };
                    self.text.replace_range(from..self.cursor, "");
                    self.place(from, false);
                }
                true
            }
            Key::Delete => {
                if !self.delete_selection() {
                    let to = if mods.ctrl {
                        self.next_word(self.cursor)
                    } else {
                        self.next_boundary(self.cursor)
                    };
                    self.text.replace_range(self.cursor..to, "");
                }
                true
            }
            Key::Char('A') if mods.ctrl && !mods.shift => {
                self.select_all();
                true
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(f: &mut TextField, key: Key) {
        assert!(f.key(key, Mods::NONE));
    }

    #[test]
    fn typing_inserts_at_the_cursor() {
        let mut f = TextField::new("ac");
        press(&mut f, Key::Left);
        f.insert("b");
        assert_eq!((f.text(), f.cursor()), ("abc", 2));
        f.insert("");
        assert_eq!(f.text(), "abc");
    }

    #[test]
    fn a_selected_field_is_replaced_by_the_first_keystroke() {
        let mut f = TextField::selected("C:\\Users\\old");
        assert_eq!(f.selection(), Some((0, 12)));
        f.insert("D:\\new");
        assert_eq!(f.text(), "D:\\new");
        assert_eq!(f.selection(), None);
    }

    #[test]
    fn deleting_never_splits_a_character() {
        let mut f = TextField::new("aé日");
        press(&mut f, Key::Backspace);
        assert_eq!(f.text(), "aé");
        press(&mut f, Key::Backspace);
        assert_eq!(f.text(), "a");
        press(&mut f, Key::Home);
        press(&mut f, Key::Delete);
        assert_eq!(f.text(), "");
        // At either end, both are harmless.
        press(&mut f, Key::Backspace);
        press(&mut f, Key::Delete);
        press(&mut f, Key::Left);
        press(&mut f, Key::Right);
        assert_eq!((f.text(), f.cursor()), ("", 0));
    }

    #[test]
    fn arrows_move_by_character_and_shift_extends() {
        let mut f = TextField::new("héllo");
        press(&mut f, Key::Home);
        press(&mut f, Key::Right);
        press(&mut f, Key::Right);
        assert_eq!(f.cursor(), 3, "é is two bytes");
        assert!(f.key(Key::Right, Mods::SHIFT));
        assert_eq!(f.selection(), Some((3, 4)));
        // Collapsing lands on the edge of the selection, not beyond it.
        press(&mut f, Key::Left);
        assert_eq!((f.cursor(), f.selection()), (3, None));
        assert!(f.key(Key::End, Mods::SHIFT));
        assert_eq!(f.selection(), Some((3, 6)));
        press(&mut f, Key::Right);
        assert_eq!(f.cursor(), 6);
    }

    #[test]
    fn ctrl_backspace_removes_one_path_segment() {
        let mut f = TextField::new("C:\\Users\\Sean\\Documents");
        assert!(f.key(Key::Backspace, Mods::CTRL));
        assert_eq!(f.text(), "C:\\Users\\Sean\\");
        assert!(f.key(Key::Backspace, Mods::CTRL));
        assert_eq!(f.text(), "C:\\Users\\");
        let mut f = TextField::new("one two");
        assert!(f.key(Key::Home, Mods::NONE));
        assert!(f.key(Key::Right, Mods::CTRL));
        assert_eq!(f.cursor(), 3);
        assert!(f.key(Key::Delete, Mods::CTRL));
        assert_eq!(f.text(), "one");
    }

    #[test]
    fn select_all_then_type_replaces_everything() {
        let mut f = TextField::new("abc");
        assert!(f.key(Key::Char('A'), Mods::CTRL));
        assert_eq!(f.selection(), Some((0, 3)));
        press(&mut f, Key::Backspace);
        assert!(f.is_empty());
    }

    #[test]
    fn control_characters_are_dropped_from_pasted_text() {
        let mut f = TextField::new("");
        f.insert("C:\\tmp\r\n");
        assert_eq!(f.text(), "C:\\tmp");
        f.insert("\t");
        assert_eq!(f.text(), "C:\\tmp");
    }

    #[test]
    fn part_of_the_text_can_be_selected_and_typed_over() {
        let mut f = TextField::new("report.pdf");
        f.select(0, 6);
        assert_eq!((f.selection(), f.cursor()), (Some((0, 6)), 6));
        f.insert("summary");
        assert_eq!(f.text(), "summary.pdf");
        // Out of range, or inside a character, is brought back to somewhere valid.
        let mut f = TextField::new("日本.txt");
        f.select(1, 400);
        assert_eq!(f.selection(), Some((0, "日本.txt".len())));
        f.select(3, 3);
        assert_eq!(f.selection(), None);
    }

    #[test]
    fn keys_that_do_not_edit_are_reported_as_unhandled() {
        let mut f = TextField::new("x");
        assert!(!f.key(Key::Enter, Mods::NONE));
        assert!(!f.key(Key::Char('K'), Mods::CTRL));
        assert!(!f.key(Key::Left, Mods::ALT), "Alt+Left is navigation, not editing");
        assert!(!f.key(Key::Up, Mods::NONE));
        assert_eq!(f.text(), "x");
    }
}
