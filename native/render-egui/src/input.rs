//! egui's input events → the core's.
//!
//! Mostly one-to-one. The exceptions are the places where the windowing layer
//! underneath egui has already interpreted the keyboard before anyone asked, and
//! each of them is undone here so the core sees what the user actually pressed:
//!
//! * **Copy, cut and paste are swallowed.** The windowing layer turns Ctrl+C,
//!   Ctrl+X and Ctrl+V into `Copy`, `Cut` and `Paste` events and sends *no key
//!   event at all* — and it tests only for Ctrl, so Ctrl+Shift+C ("copy path")
//!   also arrives as a bare `Copy`. Copy and cut are turned back into the chords
//!   they came from, using the modifiers held this frame, so the command registry
//!   resolves them like any other shortcut. Paste arrives with the clipboard text
//!   already read, and is passed on as [`InputEvent::Paste`].
//! * **A paste with no text is swallowed whole.** When the clipboard holds
//!   files and no text — which is what it holds after a copy in Explorer —
//!   Ctrl+V produces no event of any kind: not the key, not a paste. All that
//!   ever arrives is the release of V. [`PasteWatch`] recognises that release
//!   and stands the chord back up, so that pasting files works.
//! * **Alt+letter also types the letter.** Alt+D arrives as the key *and* as the
//!   text "d". The core's contract is that text is "never a shortcut", so text
//!   that immediately follows a key pressed with Alt (and without Ctrl, which
//!   together mean AltGr and do type characters) is dropped.
//! * **A drag can lose its release.** If the window loses focus while a button is
//!   down, the release goes to whoever took the focus. Losing focus therefore
//!   lets go of whatever the button was holding, and clears the hover state.
//!   It is passed on as a cancel and not as a release. A release that was
//!   made up here would be a drop, of files, on whatever the pointer happened
//!   to be over.
//! * **A release does not say what was held.** The core is told the modifier
//!   keys just before each button comes up, because a drag that ends there is
//!   a copy with Ctrl and a move with Shift.

use egui::{Event, InputState, Modifiers, MouseWheelUnit};
use sift_core::geom::Point;
use sift_core::input::{InputEvent, Key, Mods, PointerButton};
use sift_core::layout::ROW_H;

/// Rows scrolled per notch of a mouse wheel. Three is the Windows default.
pub const ROWS_PER_NOTCH: f32 = 3.0;

pub fn mods(m: Modifiers) -> Mods {
    // `command` is Ctrl everywhere but macOS, where it is Cmd; treating either
    // as Ctrl keeps one set of bindings.
    Mods { ctrl: m.ctrl || m.command, shift: m.shift, alt: m.alt }
}

/// The core's name for a key, or `None` for keys Sift has no use for.
pub fn key(k: egui::Key) -> Option<Key> {
    use egui::Key as K;
    Some(match k {
        K::Enter => Key::Enter,
        K::Escape => Key::Escape,
        K::Backspace => Key::Backspace,
        K::Delete => Key::Delete,
        K::Tab => Key::Tab,
        K::Space => Key::Space,
        K::ArrowUp => Key::Up,
        K::ArrowDown => Key::Down,
        K::ArrowLeft => Key::Left,
        K::ArrowRight => Key::Right,
        K::Home => Key::Home,
        K::End => Key::End,
        K::PageUp => Key::PageUp,
        K::PageDown => Key::PageDown,
        K::F1 => Key::F(1),
        K::F2 => Key::F(2),
        K::F3 => Key::F(3),
        K::F4 => Key::F(4),
        K::F5 => Key::F(5),
        K::F6 => Key::F(6),
        K::F7 => Key::F(7),
        K::F8 => Key::F(8),
        K::F9 => Key::F(9),
        K::F10 => Key::F(10),
        K::F11 => Key::F(11),
        K::F12 => Key::F(12),
        K::A => Key::Char('A'),
        K::B => Key::Char('B'),
        K::C => Key::Char('C'),
        K::D => Key::Char('D'),
        K::E => Key::Char('E'),
        K::F => Key::Char('F'),
        K::G => Key::Char('G'),
        K::H => Key::Char('H'),
        K::I => Key::Char('I'),
        K::J => Key::Char('J'),
        K::K => Key::Char('K'),
        K::L => Key::Char('L'),
        K::M => Key::Char('M'),
        K::N => Key::Char('N'),
        K::O => Key::Char('O'),
        K::P => Key::Char('P'),
        K::Q => Key::Char('Q'),
        K::R => Key::Char('R'),
        K::S => Key::Char('S'),
        K::T => Key::Char('T'),
        K::U => Key::Char('U'),
        K::V => Key::Char('V'),
        K::W => Key::Char('W'),
        K::X => Key::Char('X'),
        K::Y => Key::Char('Y'),
        K::Z => Key::Char('Z'),
        K::Num0 => Key::Char('0'),
        K::Num1 => Key::Char('1'),
        K::Num2 => Key::Char('2'),
        K::Num3 => Key::Char('3'),
        K::Num4 => Key::Char('4'),
        K::Num5 => Key::Char('5'),
        K::Num6 => Key::Char('6'),
        K::Num7 => Key::Char('7'),
        K::Num8 => Key::Char('8'),
        K::Num9 => Key::Char('9'),
        _ => return None,
    })
}

fn button(b: egui::PointerButton) -> PointerButton {
    match b {
        egui::PointerButton::Primary => PointerButton::Primary,
        egui::PointerButton::Secondary => PointerButton::Secondary,
        egui::PointerButton::Middle => PointerButton::Middle,
        egui::PointerButton::Extra1 => PointerButton::Back,
        egui::PointerButton::Extra2 => PointerButton::Forward,
    }
}

fn point(p: egui::Pos2) -> Point {
    Point::new(p.x, p.y)
}

/// Translate one frame's events, in order, appending to `out`.
pub fn translate(input: &InputState, out: &mut Vec<InputEvent>) {
    translate_events(&input.events, input.modifiers, input.screen_rect.height(), out);
}

/// The translation itself, on plain data so it can be tested without a context.
///
/// `held` is the modifier state for the frame; `page_height` is what one "page"
/// of wheel movement means, in logical pixels.
pub fn translate_events(events: &[Event], held: Modifiers, page_height: f32, out: &mut Vec<InputEvent>) {
    // The modifiers of the event just before this one, when that event was a
    // key going down. Text that follows such a key is that key's own text.
    let mut key_just_pressed: Option<Modifiers> = None;

    for event in events {
        let pressed_before = key_just_pressed.take();
        match event {
            Event::Key { key: k, pressed: true, repeat, modifiers, .. } => {
                key_just_pressed = Some(*modifiers);
                if let Some(key) = key(*k) {
                    out.push(InputEvent::Key { key, mods: mods(*modifiers), repeat: *repeat });
                }
            }
            Event::Text(text) => {
                let accelerator = pressed_before.is_some_and(|m| m.alt && !(m.ctrl || m.command));
                if !accelerator && !text.is_empty() {
                    out.push(InputEvent::Text(text.clone()));
                }
            }
            Event::Ime(egui::ImeEvent::Commit(text)) => {
                if !text.is_empty() {
                    out.push(InputEvent::Text(text.clone()));
                }
            }
            Event::Copy => out.push(chord_for('C', held)),
            Event::Cut => out.push(chord_for('X', held)),
            Event::Paste(text) => out.push(InputEvent::Paste(text.clone())),
            Event::PointerMoved(p) => out.push(InputEvent::PointerMove { pos: point(*p) }),
            Event::PointerButton { pos, button: b, pressed, modifiers } => {
                if *pressed {
                    out.push(InputEvent::PointerDown { pos: point(*pos), button: button(*b), mods: mods(*modifiers) });
                } else {
                    out.push(InputEvent::Mods(mods(*modifiers)));
                    out.push(InputEvent::PointerUp { pos: point(*pos), button: button(*b) });
                }
            }
            Event::PointerGone => out.push(InputEvent::PointerLeave),
            Event::MouseWheel { unit, delta, modifiers } => {
                // Ctrl+wheel and Shift+wheel mean zoom and sideways scrolling,
                // neither of which exists here. They do nothing rather than
                // scroll, so that giving them their meaning later is not a
                // change in behaviour.
                if modifiers.ctrl || modifiers.command || modifiers.shift {
                    continue;
                }
                let dy = match unit {
                    MouseWheelUnit::Point => delta.y,
                    MouseWheelUnit::Line => delta.y * ROWS_PER_NOTCH * ROW_H,
                    MouseWheelUnit::Page => delta.y * page_height,
                };
                if dy != 0.0 && dy.is_finite() {
                    out.push(InputEvent::Wheel { dy });
                }
            }
            Event::WindowFocused(false) => {
                out.push(InputEvent::PointerCancel);
                out.push(InputEvent::PointerLeave);
            }
            _ => {}
        }
    }
}

/// How long after Ctrl was last seen held a release of V still counts as the
/// end of Ctrl+V. People let go of the two keys in either order.
pub const CHORD_MEMORY_MS: i64 = 1_000;

/// Notices a paste that the window layer swallowed whole.
///
/// The windowing layer answers Ctrl+V, and on Windows Shift+Insert, by reading
/// the clipboard's text itself. If there is text it sends a paste; if there is
/// none it sends nothing at all, and the key press is not reported either way.
/// With files on the clipboard there is no text, so the only trace the chord
/// leaves is the key coming back up. This watches for that: a release of V
/// (or Insert) whose press was never seen, that no paste answered, with Ctrl
/// (or Shift) held then or a moment before.
///
/// It is fed every frame, because it has to remember: the press and the
/// release are frames apart, and the modifier is often let go of first.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct PasteWatch {
    /// A press of V was reported, so it was typing, not a chord.
    v_down: bool,
    insert_down: bool,
    /// The window layer sent a paste for the chord in progress.
    answered: bool,
    /// When Ctrl and Shift were last seen held.
    ctrl_at: Option<i64>,
    shift_at: Option<i64>,
}

impl PasteWatch {
    /// Look at one frame's events. `held` is the modifier state of the frame
    /// and `now_ms` its time. Returns whether a paste nobody reported has
    /// just ended, in which case the chord is to be delivered now.
    pub fn observe(&mut self, events: &[Event], held: Modifiers, now_ms: i64) -> bool {
        use egui::Key as K;
        if held.ctrl || held.command {
            self.ctrl_at = Some(now_ms);
        }
        if held.shift {
            self.shift_at = Some(now_ms);
        }
        let recent = |at: Option<i64>| at.is_some_and(|at| (0..=CHORD_MEMORY_MS).contains(&(now_ms - at)));
        let mut swallowed = false;
        for event in events {
            match event {
                Event::Paste(_) => self.answered = true,
                Event::Key { key: K::V, pressed: true, .. } => self.v_down = true,
                Event::Key { key: K::Insert, pressed: true, .. } => self.insert_down = true,
                Event::Key { key: K::V, pressed: false, modifiers, .. } => {
                    let chord = modifiers.ctrl || modifiers.command || recent(self.ctrl_at);
                    swallowed |= chord && !self.v_down && !self.answered;
                    self.v_down = false;
                    self.answered = false;
                }
                Event::Key { key: K::Insert, pressed: false, modifiers, .. } => {
                    let chord = modifiers.shift || recent(self.shift_at);
                    swallowed |= chord && !self.insert_down && !self.answered;
                    self.insert_down = false;
                    self.answered = false;
                }
                // A chord begun in another window is not this one's to finish.
                Event::WindowFocused(false) => *self = PasteWatch::default(),
                _ => {}
            }
        }
        swallowed
    }

    /// The key event to deliver when [`PasteWatch::observe`] says so: Ctrl+V,
    /// whichever keys it was, since that is what the registry binds.
    pub fn chord() -> InputEvent {
        InputEvent::Key { key: Key::Char('V'), mods: Mods { ctrl: true, shift: false, alt: false }, repeat: false }
    }
}

/// The key event a swallowed copy or cut stood for.
fn chord_for(letter: char, held: Modifiers) -> InputEvent {
    let held = mods(held);
    // Ctrl is what made it a copy or cut in the first place, so it is set even
    // if the key has been released by the time the frame is read.
    InputEvent::Key { key: Key::Char(letter), mods: Mods { ctrl: true, ..held }, repeat: false }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{pos2, vec2};

    const NONE: Modifiers = Modifiers::NONE;
    const CTRL: Modifiers = Modifiers { alt: false, ctrl: true, shift: false, mac_cmd: false, command: true };
    const ALT: Modifiers = Modifiers { alt: true, ctrl: false, shift: false, mac_cmd: false, command: false };
    const ALT_GR: Modifiers = Modifiers { alt: true, ctrl: true, shift: false, mac_cmd: false, command: true };
    const CTRL_SHIFT: Modifiers =
        Modifiers { alt: false, ctrl: true, shift: true, mac_cmd: false, command: true };

    fn key_down(k: egui::Key, modifiers: Modifiers) -> Event {
        Event::Key { key: k, physical_key: None, pressed: true, repeat: false, modifiers }
    }

    fn run(events: &[Event], held: Modifiers) -> Vec<InputEvent> {
        let mut out = Vec::new();
        translate_events(events, held, 600.0, &mut out);
        out
    }

    fn pressed(key: Key, mods: Mods) -> InputEvent {
        InputEvent::Key { key, mods, repeat: false }
    }

    #[test]
    fn typing_arrives_as_a_key_and_its_text() {
        let out = run(&[key_down(egui::Key::A, NONE), Event::Text("a".into())], NONE);
        assert_eq!(out, vec![pressed(Key::Char('A'), Mods::NONE), InputEvent::Text("a".into())]);
    }

    #[test]
    fn an_alt_chord_does_not_also_type_its_letter() {
        // Alt+D focuses the address bar. If the "d" were let through it would
        // replace the selected path with the letter d.
        let out = run(&[key_down(egui::Key::D, ALT), Event::Text("d".into())], ALT);
        assert_eq!(out, vec![pressed(Key::Char('D'), Mods::ALT)]);
    }

    #[test]
    fn alt_gr_still_types() {
        // AltGr is Ctrl+Alt, and on many layouts it is the only way to type @ or €.
        let out = run(&[key_down(egui::Key::Q, ALT_GR), Event::Text("@".into())], ALT_GR);
        assert_eq!(out.last(), Some(&InputEvent::Text("@".into())));
    }

    #[test]
    fn text_is_only_dropped_when_it_directly_follows_the_alt_key_press() {
        // Committed by an input method while Alt happens to be held: no key
        // press came first, so it is text.
        assert_eq!(run(&[Event::Text("x".into())], ALT), vec![InputEvent::Text("x".into())]);
        // A key release in between breaks the pairing too.
        let released =
            Event::Key { key: egui::Key::D, physical_key: None, pressed: false, repeat: false, modifiers: ALT };
        let out = run(&[key_down(egui::Key::D, ALT), released, Event::Text("x".into())], ALT);
        assert_eq!(out, vec![pressed(Key::Char('D'), Mods::ALT), InputEvent::Text("x".into())]);
    }

    #[test]
    fn swallowed_copy_and_cut_become_their_chords_again() {
        assert_eq!(run(&[Event::Copy], CTRL), vec![pressed(Key::Char('C'), Mods::CTRL)]);
        assert_eq!(run(&[Event::Copy], CTRL_SHIFT), vec![pressed(Key::Char('C'), Mods::CTRL_SHIFT)]);
        assert_eq!(run(&[Event::Cut], CTRL), vec![pressed(Key::Char('X'), Mods::CTRL)]);
        // Released before the frame was read: it was still a Ctrl chord.
        assert_eq!(run(&[Event::Copy], NONE), vec![pressed(Key::Char('C'), Mods::CTRL)]);
    }

    #[test]
    fn the_reconstructed_copy_path_chord_resolves_to_the_command() {
        use sift_core::command::{resolve, Command};
        use sift_core::input::Chord;
        let out = run(&[Event::Copy], CTRL_SHIFT);
        let InputEvent::Key { key, mods, .. } = out[0] else { panic!("expected a key") };
        assert_eq!(resolve(Chord::new(mods, key), false), Some(Command::CopyPath));
    }

    #[test]
    fn paste_carries_the_text_the_window_layer_already_read() {
        assert_eq!(run(&[Event::Paste("C:\\Users".into())], CTRL), vec![InputEvent::Paste("C:\\Users".into())]);
    }

    // ---- a paste with no text ----------------------------------------------------

    fn key_up(k: egui::Key, modifiers: Modifiers) -> Event {
        Event::Key { key: k, physical_key: None, pressed: false, repeat: false, modifiers }
    }

    const SHIFT: Modifiers = Modifiers { alt: false, ctrl: false, shift: true, mac_cmd: false, command: false };
    const T: i64 = 1_796_116_545_509;

    #[test]
    fn a_paste_the_window_layer_swallowed_is_noticed_when_the_key_comes_up() {
        // Files on the clipboard, no text: Ctrl goes down, V goes down and is
        // not reported, and V comes up.
        let mut watch = PasteWatch::default();
        assert!(!watch.observe(&[], CTRL, T), "Ctrl alone is nothing");
        assert!(!watch.observe(&[], CTRL, T + 16), "the press of V is not reported at all");
        assert!(watch.observe(&[key_up(egui::Key::V, CTRL)], CTRL, T + 90));
        // Once. Letting go of Ctrl afterwards is not a second paste.
        assert!(!watch.observe(&[], NONE, T + 140));
        assert_eq!(PasteWatch::chord(), pressed(Key::Char('V'), Mods::CTRL));
    }

    #[test]
    fn letting_go_of_ctrl_first_is_still_a_paste() {
        let mut watch = PasteWatch::default();
        watch.observe(&[], CTRL, T);
        // Ctrl is up by the time V is: neither the frame nor the event has it.
        assert!(!watch.observe(&[], NONE, T + 60));
        assert!(watch.observe(&[key_up(egui::Key::V, NONE)], NONE, T + 95));
    }

    #[test]
    fn a_paste_that_was_answered_is_not_delivered_twice() {
        // Text on the clipboard: the window layer sends the paste at the
        // press, and the release must not add a second one.
        let mut watch = PasteWatch::default();
        assert!(!watch.observe(&[Event::Paste("C:\\Users".into())], CTRL, T));
        assert!(!watch.observe(&[key_up(egui::Key::V, CTRL)], CTRL, T + 80));
        // And the next chord starts clean: this one has no text behind it.
        assert!(watch.observe(&[key_up(egui::Key::V, CTRL)], CTRL, T + 900));
    }

    #[test]
    fn typing_a_v_is_not_a_paste() {
        let mut watch = PasteWatch::default();
        // Typed while Ctrl happened to have been held a moment ago.
        watch.observe(&[], CTRL, T);
        assert!(!watch.observe(&[key_down(egui::Key::V, NONE), Event::Text("v".into())], NONE, T + 200));
        assert!(!watch.observe(&[key_up(egui::Key::V, NONE)], NONE, T + 260));
        // Press and release in one frame.
        assert!(!watch.observe(&[key_down(egui::Key::V, NONE), key_up(egui::Key::V, NONE)], NONE, T + 400));
        // A press that was reported with Ctrl held is an ordinary key event,
        // which the registry already resolves; nothing is added to it.
        assert!(!watch.observe(&[key_down(egui::Key::V, CTRL), key_up(egui::Key::V, CTRL)], CTRL, T + 600));
    }

    #[test]
    fn a_release_with_no_sign_of_ctrl_is_ignored() {
        // V pressed in another window and let go of in this one.
        let mut watch = PasteWatch::default();
        assert!(!watch.observe(&[key_up(egui::Key::V, NONE)], NONE, T));
        // Ctrl was held, but too long ago to be part of this.
        watch.observe(&[], CTRL, T + 1_000);
        assert!(!watch.observe(&[key_up(egui::Key::V, NONE)], NONE, T + 1_000 + CHORD_MEMORY_MS + 1));
        // Just inside the time it still counts.
        watch.observe(&[], CTRL, T + 10_000);
        assert!(watch.observe(&[key_up(egui::Key::V, NONE)], NONE, T + 10_000 + CHORD_MEMORY_MS));
        // A clock that went backwards proves nothing.
        watch.observe(&[], CTRL, T + 50_000);
        assert!(!watch.observe(&[key_up(egui::Key::V, NONE)], NONE, T + 40_000));
    }

    #[test]
    fn losing_the_window_forgets_a_chord_in_progress() {
        let mut watch = PasteWatch::default();
        watch.observe(&[], CTRL, T);
        assert!(!watch.observe(&[Event::WindowFocused(false)], NONE, T + 20));
        assert_eq!(watch, PasteWatch::default());
        assert!(!watch.observe(&[Event::WindowFocused(true), key_up(egui::Key::V, NONE)], NONE, T + 60));
    }

    #[test]
    fn shift_insert_is_the_same_paste() {
        let mut watch = PasteWatch::default();
        watch.observe(&[], SHIFT, T);
        assert!(watch.observe(&[key_up(egui::Key::Insert, SHIFT)], SHIFT, T + 70));
        // Insert alone is reported like any key, and is not a paste.
        assert!(!watch.observe(&[key_down(egui::Key::Insert, NONE), key_up(egui::Key::Insert, NONE)], NONE, T + 300));
        // Shift held for typing does not make a later V into one.
        watch.observe(&[], SHIFT, T + 400);
        assert!(!watch.observe(&[key_up(egui::Key::V, NONE)], NONE, T + 450));
    }

    #[test]
    fn the_chord_it_stands_up_is_the_one_the_registry_binds_to_paste() {
        use sift_core::command::{resolve, Command};
        use sift_core::input::Chord;
        let InputEvent::Key { key, mods, repeat } = PasteWatch::chord() else { panic!("expected a key") };
        assert!(!repeat);
        assert_eq!(resolve(Chord::new(mods, key), false), Some(Command::Paste));
    }

    #[test]
    fn key_releases_and_unknown_keys_are_not_forwarded() {
        let released =
            Event::Key { key: egui::Key::A, physical_key: None, pressed: false, repeat: false, modifiers: NONE };
        assert!(run(&[released], NONE).is_empty());
        assert!(run(&[key_down(egui::Key::Insert, NONE)], NONE).is_empty());
        assert_eq!(key(egui::Key::F5), Some(Key::F(5)));
        assert_eq!(key(egui::Key::F13), None);
    }

    #[test]
    fn repeats_are_marked() {
        let held =
            Event::Key { key: egui::Key::ArrowDown, physical_key: None, pressed: true, repeat: true, modifiers: NONE };
        assert_eq!(run(&[held], NONE), vec![InputEvent::Key { key: Key::Down, mods: Mods::NONE, repeat: true }]);
    }

    #[test]
    fn the_pointer_is_reported_in_order() {
        let at = pos2(40.0, 90.0);
        let out = run(
            &[
                Event::PointerMoved(at),
                Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: true, modifiers: CTRL },
                Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: false, modifiers: CTRL },
                Event::PointerButton { pos: at, button: egui::PointerButton::Extra1, pressed: true, modifiers: NONE },
                Event::PointerGone,
            ],
            NONE,
        );
        let p = Point::new(40.0, 90.0);
        assert_eq!(
            out,
            vec![
                InputEvent::PointerMove { pos: p },
                InputEvent::PointerDown { pos: p, button: PointerButton::Primary, mods: Mods::CTRL },
                // What was held when it came up, and then that it came up.
                InputEvent::Mods(Mods::CTRL),
                InputEvent::PointerUp { pos: p, button: PointerButton::Primary },
                InputEvent::PointerDown { pos: p, button: PointerButton::Back, mods: Mods::NONE },
                InputEvent::PointerLeave,
            ]
        );
    }

    #[test]
    fn one_wheel_notch_is_three_rows_and_up_reveals_what_is_above() {
        let wheel = |unit, y, modifiers| Event::MouseWheel { unit, delta: vec2(0.0, y), modifiers };
        assert_eq!(
            run(&[wheel(MouseWheelUnit::Line, 1.0, NONE)], NONE),
            vec![InputEvent::Wheel { dy: 3.0 * ROW_H }],
            "away from the user is positive, which the core reads as revealing what is above"
        );
        assert_eq!(run(&[wheel(MouseWheelUnit::Line, -2.0, NONE)], NONE), vec![InputEvent::Wheel { dy: -6.0 * ROW_H }]);
        assert_eq!(run(&[wheel(MouseWheelUnit::Point, -17.5, NONE)], NONE), vec![InputEvent::Wheel { dy: -17.5 }]);
        assert_eq!(run(&[wheel(MouseWheelUnit::Page, -1.0, NONE)], NONE), vec![InputEvent::Wheel { dy: -600.0 }]);
        assert!(run(&[wheel(MouseWheelUnit::Line, 0.0, NONE)], NONE).is_empty());
        assert!(run(&[wheel(MouseWheelUnit::Line, f32::NAN, NONE)], NONE).is_empty());
        assert!(run(&[wheel(MouseWheelUnit::Line, 1.0, CTRL)], CTRL).is_empty(), "Ctrl+wheel is reserved");
    }

    #[test]
    fn losing_focus_lets_go_of_a_drag_without_a_release_and_clears_the_hover() {
        let at = pos2(500.0, 200.0);
        let out = run(
            &[
                Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: true, modifiers: NONE },
                Event::PointerMoved(pos2(520.0, 90.0)),
                Event::WindowFocused(false),
            ],
            NONE,
        );
        // Not a release: where the pointer was when the window was lost is
        // not somewhere anything was let go of.
        assert_eq!(out[2..], [InputEvent::PointerCancel, InputEvent::PointerLeave]);
        assert!(!out.iter().any(|e| matches!(e, InputEvent::PointerUp { .. })), "{out:?}");
        assert!(run(&[Event::WindowFocused(true)], NONE).is_empty(), "gaining focus is not an event");
    }

    #[test]
    fn an_input_method_commit_is_text() {
        let out = run(&[Event::Ime(egui::ImeEvent::Commit("日本".into()))], NONE);
        assert_eq!(out, vec![InputEvent::Text("日本".into())]);
        assert!(run(&[Event::Ime(egui::ImeEvent::Preedit("に".into()))], NONE).is_empty());
    }
}
