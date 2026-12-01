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
//! * **Alt+letter also types the letter.** Alt+D arrives as the key *and* as the
//!   text "d". The core's contract is that text is "never a shortcut", so text
//!   that immediately follows a key pressed with Alt (and without Ctrl, which
//!   together mean AltGr and do type characters) is dropped.
//! * **A drag can lose its release.** If the window loses focus while a button is
//!   down, the release goes to whoever took the focus. Losing focus therefore
//!   ends any drag and clears the hover state.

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
    let mut last_pos = Point::new(0.0, 0.0);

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
            Event::PointerMoved(p) => {
                last_pos = point(*p);
                out.push(InputEvent::PointerMove { pos: last_pos });
            }
            Event::PointerButton { pos, button: b, pressed, modifiers } => {
                last_pos = point(*pos);
                out.push(if *pressed {
                    InputEvent::PointerDown { pos: last_pos, button: button(*b), mods: mods(*modifiers) }
                } else {
                    InputEvent::PointerUp { pos: last_pos, button: button(*b) }
                });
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
                out.push(InputEvent::PointerUp { pos: last_pos, button: PointerButton::Primary });
                out.push(InputEvent::PointerLeave);
            }
            _ => {}
        }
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
    fn losing_focus_ends_a_drag_and_clears_the_hover() {
        let at = pos2(500.0, 200.0);
        let out = run(
            &[
                Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: true, modifiers: NONE },
                Event::WindowFocused(false),
            ],
            NONE,
        );
        let p = Point::new(500.0, 200.0);
        assert_eq!(
            out[1..],
            [InputEvent::PointerUp { pos: p, button: PointerButton::Primary }, InputEvent::PointerLeave]
        );
        assert!(run(&[Event::WindowFocused(true)], NONE).is_empty(), "gaining focus is not an event");
    }

    #[test]
    fn an_input_method_commit_is_text() {
        let out = run(&[Event::Ime(egui::ImeEvent::Commit("日本".into()))], NONE);
        assert_eq!(out, vec![InputEvent::Text("日本".into())]);
        assert!(run(&[Event::Ime(egui::ImeEvent::Preedit("に".into()))], NONE).is_empty());
    }
}
