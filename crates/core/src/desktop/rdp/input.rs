//! Keys and the mouse, turned into RDP's input operations.

use std::collections::HashMap;

use ironrdp_input::{MouseButton, MousePosition, Operation, Scancode, WheelRotations};

use crate::desktop::{Input, keys};

/// Keysyms of Control and Alt, left and right: while one is held, letters go as keys.
const CHORD_KEYS: [u32; 4] = [0xffe3, 0xffe4, 0xffe9, 0xffea];

/// Keys and mouse buttons held, to turn `Input` into RDP's input operations.
#[derive(Default)]
pub(super) struct Controls {
    /// The mouse buttons last reported, in `Input::Pointer`'s bits.
    buttons: u8,
    /// Keys held down, by keysym, with what lets go of each.
    keys: HashMap<u32, Operation>,
}

impl Controls {
    /// What `input` means for RDP. Characters go as text, so the server's keyboard layout
    /// can't change them, except letters, digits and space while Control or Alt is held,
    /// which go as keys so shortcuts work.
    pub(super) fn operations(&mut self, input: Input) -> Vec<Operation> {
        match input {
            Input::Key {
                keysym,
                down: false,
            } => self.keys.remove(&keysym).into_iter().collect(),
            Input::Key { keysym, down: true } => {
                let chord = self.keys.keys().any(|k| CHORD_KEYS.contains(k));
                let (press, release) = match (keys::character(keysym), keys::scancode(keysym)) {
                    (Some(c), code) if !chord || code.is_none() => (
                        Operation::UnicodeKeyPressed(c),
                        Operation::UnicodeKeyReleased(c),
                    ),
                    (_, Some(code)) => {
                        let code = Scancode::from_u16(code);
                        (Operation::KeyPressed(code), Operation::KeyReleased(code))
                    }
                    _ => return Vec::new(),
                };
                self.keys.insert(keysym, release);
                vec![press]
            }
            Input::Pointer { x, y, buttons } => {
                let mut ops = vec![Operation::MouseMove(MousePosition { x, y })];
                for (bit, button) in [
                    (1, MouseButton::Left),
                    (2, MouseButton::Middle),
                    (4, MouseButton::Right),
                ] {
                    match (self.buttons & bit != 0, buttons & bit != 0) {
                        (false, true) => ops.push(Operation::MouseButtonPressed(button)),
                        (true, false) => ops.push(Operation::MouseButtonReleased(button)),
                        _ => {}
                    }
                }
                for (bit, rotation_units) in [(8, 120), (16, -120)] {
                    if buttons & bit != 0 && self.buttons & bit == 0 {
                        ops.push(Operation::WheelRotations(WheelRotations {
                            is_vertical: true,
                            rotation_units,
                        }));
                    }
                }
                self.buttons = buttons;
                ops
            }
            Input::Clipboard(_) | Input::Resize { .. } => Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(keysym: u32, down: bool) -> Input {
        Input::Key { keysym, down }
    }

    #[test]
    fn characters_go_as_text_and_keys_without_one_as_scancodes() {
        let mut c = Controls::default();
        assert!(matches!(
            c.operations(key(0xe9, true))[..],
            [Operation::UnicodeKeyPressed('é')]
        ));
        assert!(matches!(
            c.operations(key(0xe9, false))[..],
            [Operation::UnicodeKeyReleased('é')]
        ));
        let enter = Scancode::from_u16(0x1c);
        assert!(
            matches!(c.operations(key(0xff0d, true))[..], [Operation::KeyPressed(s)] if s == enter)
        );
        assert!(c.operations(key(0xffca, true)).is_empty());
    }

    #[test]
    fn letters_go_as_keys_while_control_is_held_and_let_go_the_way_they_went() {
        let mut c = Controls::default();
        let a = Scancode::from_u16(0x1e);
        c.operations(key(0x61, true));
        c.operations(key(0xffe3, true));
        assert!(matches!(
            c.operations(key(0x63, true))[..],
            [Operation::KeyPressed(_)]
        ));
        c.operations(key(0xffe3, false));
        assert!(matches!(
            c.operations(key(0x61, false))[..],
            [Operation::UnicodeKeyReleased('a')]
        ));
        c.operations(key(0xffe9, true));
        assert!(matches!(c.operations(key(0x61, true))[..], [Operation::KeyPressed(s)] if s == a));
        c.operations(key(0xffe9, false));
        assert!(
            matches!(c.operations(key(0x61, false))[..], [Operation::KeyReleased(s)] if s == a)
        );
    }

    #[test]
    fn buttons_change_and_the_wheel_turns_once_per_press() {
        let mut c = Controls::default();
        let pointer = |buttons| Input::Pointer {
            x: 5,
            y: 6,
            buttons,
        };
        assert!(matches!(
            c.operations(pointer(1))[..],
            [
                Operation::MouseMove(MousePosition { x: 5, y: 6 }),
                Operation::MouseButtonPressed(MouseButton::Left)
            ]
        ));
        assert!(matches!(
            c.operations(pointer(1 | 8))[..],
            [
                Operation::MouseMove(_),
                Operation::WheelRotations(WheelRotations {
                    is_vertical: true,
                    rotation_units: 120
                })
            ]
        ));
        assert!(matches!(
            c.operations(pointer(16))[..],
            [
                Operation::MouseMove(_),
                Operation::MouseButtonReleased(MouseButton::Left),
                Operation::WheelRotations(WheelRotations {
                    rotation_units: -120,
                    ..
                })
            ]
        ));
    }
}
