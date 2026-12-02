//! Input, as the core understands it.
//!
//! The window layer translates whatever its toolkit reports into these and hands
//! them over; nothing above this line knows what a toolkit is. That is what lets a
//! test press keys and click rows with no window.

use crate::geom::Point;
use std::path::PathBuf;

/// A key, by meaning rather than by scan code.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Key {
    Enter,
    Escape,
    Backspace,
    Delete,
    Tab,
    Space,
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    PageUp,
    PageDown,
    /// `F(5)` is F5.
    F(u8),
    /// A letter or digit key, upper case: `Char('L')` for the L key.
    Char(char),
}

/// Modifier keys held during an event.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct Mods {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}

impl Mods {
    pub const NONE: Mods = Mods { ctrl: false, shift: false, alt: false };
    pub const CTRL: Mods = Mods { ctrl: true, shift: false, alt: false };
    pub const SHIFT: Mods = Mods { ctrl: false, shift: true, alt: false };
    pub const ALT: Mods = Mods { ctrl: false, shift: false, alt: true };
    pub const CTRL_SHIFT: Mods = Mods { ctrl: true, shift: true, alt: false };
}

/// A key together with the modifiers it was pressed with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Chord {
    pub mods: Mods,
    pub key: Key,
}

impl Chord {
    pub const fn new(mods: Mods, key: Key) -> Chord {
        Chord { mods, key }
    }

    /// `Ctrl+Shift+P`, the way a menu would print it.
    pub fn label(self) -> String {
        let mut s = String::new();
        if self.mods.ctrl {
            s.push_str("Ctrl+");
        }
        if self.mods.alt {
            s.push_str("Alt+");
        }
        if self.mods.shift {
            s.push_str("Shift+");
        }
        match self.key {
            Key::Enter => s.push_str("Enter"),
            Key::Escape => s.push_str("Esc"),
            Key::Backspace => s.push_str("Backspace"),
            Key::Delete => s.push_str("Del"),
            Key::Tab => s.push_str("Tab"),
            Key::Space => s.push_str("Space"),
            Key::Up => s.push_str("Up"),
            Key::Down => s.push_str("Down"),
            Key::Left => s.push_str("Left"),
            Key::Right => s.push_str("Right"),
            Key::Home => s.push_str("Home"),
            Key::End => s.push_str("End"),
            Key::PageUp => s.push_str("PgUp"),
            Key::PageDown => s.push_str("PgDn"),
            Key::F(n) => s.push_str(&format!("F{n}")),
            Key::Char(c) => s.push(c),
        }
        s
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PointerButton {
    Primary,
    Secondary,
    Middle,
    /// The mouse's "back" thumb button.
    Back,
    /// The mouse's "forward" thumb button.
    Forward,
}

/// One thing the user (or the clock) did.
#[derive(Debug, Clone, PartialEq)]
pub enum InputEvent {
    /// A key went down. `repeat` is set for auto-repeat while it is held.
    Key { key: Key, mods: Mods, repeat: bool },
    /// Committed text: typing or an input method, never a shortcut.
    Text(String),
    /// Text the window layer has already taken from the clipboard. Toolkits that
    /// intercept the paste shortcut deliver this instead of the key; a layer that
    /// delivers the key gets an [`Effect::ReadClipboard`](crate::state::Effect)
    /// back and answers it. Either way the text ends up in the focused field.
    Paste(String),
    PointerMove { pos: Point },
    PointerDown { pos: Point, button: PointerButton, mods: Mods },
    PointerUp { pos: Point, button: PointerButton },
    PointerLeave,
    /// The button that is down will not be reported coming up: the window
    /// lost the keyboard while it was held. This is not a release. Whatever
    /// was being dragged stays where it was, and nothing is dropped.
    PointerCancel,
    /// Which modifier keys are held. Sent when that changes, and again just
    /// before a button comes up, so that a drag knows whether it is let go of
    /// as a copy or as a move.
    Mods(Mods),
    /// Files dragged from another program are over the window: how many.
    /// Zero when they have left it without being dropped.
    FilesHover { count: usize },
    /// Files dragged from another program were let go of over the window.
    FilesDropped { paths: Vec<PathBuf> },
    /// Vertical scroll in logical pixels; positive moves the content down, i.e.
    /// reveals what is above.
    Wheel { dy: f32 },
    Resize { w: f32, h: f32 },
    /// The time, in milliseconds since the Unix epoch. Sent once per frame; it is
    /// the only clock the core has.
    Tick { now_ms: i64 },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chords_print_the_way_a_menu_would() {
        assert_eq!(Chord::new(Mods::CTRL_SHIFT, Key::Char('P')).label(), "Ctrl+Shift+P");
        assert_eq!(Chord::new(Mods::ALT, Key::Left).label(), "Alt+Left");
        assert_eq!(Chord::new(Mods::NONE, Key::F(5)).label(), "F5");
        assert_eq!(Chord::new(Mods::NONE, Key::Backspace).label(), "Backspace");
    }
}
