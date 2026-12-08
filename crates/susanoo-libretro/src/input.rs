//! The RetroPad as the game's keyboard.
//!
//! A Pokémon Essentials game is an RPG Maker game: its menus, its text and its
//! debug keys were designed for a PC keyboard, and the game reads keys through
//! RGSS `Input` (volumes, the run key, page keys, Alt's speed-up). So the
//! RetroPad is translated into the PC keys a frontend's user expects, one fixed
//! key per button, the way the frontends' PC-game layouts describe it
//! (PokeDaisy's PC GAME BUTTONS: Enter, Esc, Alt, Shift, Ctrl, A/S/D/Q/W and the
//! arrows).
//!
//! The mapping is data, not policy: PokeDaisy sends a RetroPad bit per *action*
//! ("the key ENTER is bit 8"), so the table below is the contract:
//!
//! | bit | RetroPad | key        |
//! |----:|----------|------------|
//! | 0   | B        | Escape     |
//! | 1   | Y        | A          |
//! | 2   | SELECT   | (none)     |
//! | 3   | START    | Left Alt   |
//! | 4-7 | D-pad    | arrow keys |
//! | 8   | A        | Enter      |
//! | 9   | X        | Left Shift |
//! | 10  | L        | Q          |
//! | 11  | R        | W          |
//! | 12  | L2       | Left Ctrl  |
//! | 13  | R2       | Right Shift|
//! | 14  | L3       | S          |
//! | 15  | R3       | D          |
//!
//! SELECT has no key on purpose: a frontend's SELECT is its own menu, and no PC
//! key corresponds to it (the mkxp-z core's layout leaves it unbound too).

use susanoo_input::scancode;

use crate::abi::joypad;

/// One RetroPad bit and the key it presses; `None` is a button with no key.
pub const BUTTONS: [(u32, Option<u16>); joypad::BUTTONS as usize] = [
    (joypad::B, Some(scancode::ESCAPE)),
    (joypad::Y, Some(scancode::A)),
    (joypad::SELECT, None),
    (joypad::START, Some(scancode::LALT)),
    (joypad::UP, Some(scancode::UP)),
    (joypad::DOWN, Some(scancode::DOWN)),
    (joypad::LEFT, Some(scancode::LEFT)),
    (joypad::RIGHT, Some(scancode::RIGHT)),
    (joypad::A, Some(scancode::RETURN)),
    (joypad::X, Some(scancode::LSHIFT)),
    (joypad::L, Some(scancode::Q)),
    (joypad::R, Some(scancode::W)),
    (joypad::L2, Some(scancode::LCTRL)),
    (joypad::R2, Some(scancode::RSHIFT)),
    (joypad::L3, Some(scancode::S)),
    (joypad::R3, Some(scancode::D)),
];

/// The key a RetroPad bit presses, if any (the mapping's table, for the
/// tests and the documentation above).
#[cfg(test)]
pub fn scancode_for(bit: u32) -> Option<u16> {
    BUTTONS
        .iter()
        .find(|(known, _)| *known == bit)
        .and_then(|(_, key)| *key)
}

/// The buttons `now` holds that `before` did not, and the other way round: the
/// keys to press and to release for one frame's pad state. A frontend's mask
/// can carry bits past the RetroPad; they are ignored.
pub fn changes(before: u32, now: u32) -> (Vec<i32>, Vec<i32>) {
    let mut pressed = Vec::new();
    let mut released = Vec::new();
    for (bit, key) in BUTTONS {
        let Some(key) = key else {
            continue;
        };
        let held = now & (1 << bit) != 0;
        let was = before & (1 << bit) != 0;
        if held && !was {
            pressed.push(i32::from(key));
        } else if !held && was {
            released.push(i32::from(key));
        }
    }
    (pressed, released)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The bits PokeDaisy's PC game buttons send (`PcAction.coreBit`): each
    /// action's key must be the one a PC game reads for it.
    #[test]
    fn the_buttons_are_the_pc_keys_the_frontends_name() {
        assert_eq!(scancode_for(joypad::A), Some(scancode::RETURN), "ENTER");
        assert_eq!(scancode_for(joypad::B), Some(scancode::ESCAPE), "ESC");
        assert_eq!(scancode_for(joypad::START), Some(scancode::LALT), "ALT");
        assert_eq!(
            scancode_for(joypad::X),
            Some(scancode::LSHIFT),
            "LEFT SHIFT"
        );
        assert_eq!(scancode_for(joypad::R2), Some(scancode::RSHIFT), "SHIFT");
        assert_eq!(scancode_for(joypad::L2), Some(scancode::LCTRL), "CTRL");
        assert_eq!(scancode_for(joypad::Y), Some(scancode::A), "A KEY");
        assert_eq!(scancode_for(joypad::L3), Some(scancode::S), "S KEY");
        assert_eq!(scancode_for(joypad::R3), Some(scancode::D), "D KEY");
        assert_eq!(scancode_for(joypad::L), Some(scancode::Q), "Q KEY");
        assert_eq!(scancode_for(joypad::R), Some(scancode::W), "W KEY");
        assert_eq!(scancode_for(joypad::UP), Some(scancode::UP));
        assert_eq!(scancode_for(joypad::DOWN), Some(scancode::DOWN));
        assert_eq!(scancode_for(joypad::LEFT), Some(scancode::LEFT));
        assert_eq!(scancode_for(joypad::RIGHT), Some(scancode::RIGHT));
        assert_eq!(scancode_for(joypad::SELECT), None);
        assert_eq!(scancode_for(99), None, "outside the RetroPad");
    }

    #[test]
    fn a_frame_presses_and_releases_only_what_changed() {
        let (pressed, released) = changes(0, (1 << joypad::A) | (1 << joypad::LEFT));
        assert_eq!(
            pressed,
            vec![i32::from(scancode::LEFT), i32::from(scancode::RETURN)],
            "in RetroPad bit order"
        );
        assert!(released.is_empty());

        let (pressed, released) = changes(
            (1 << joypad::A) | (1 << joypad::SELECT),
            1 << joypad::SELECT,
        );
        assert!(pressed.is_empty());
        assert_eq!(released, vec![i32::from(scancode::RETURN)]);

        // A held key is neither pressed again nor released.
        let (pressed, released) = changes(1 << joypad::B, 1 << joypad::B);
        assert!(pressed.is_empty() && released.is_empty());

        // Bits past the RetroPad are no keys.
        let (pressed, released) = changes(0, 1 << 20);
        assert!(pressed.is_empty() && released.is_empty());
    }
}
