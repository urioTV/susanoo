//! Game controller translation.
//!
//! The engine reads the pad's A/B/X/Y, D-pad, shoulders and left stick through
//! mkxp-z's own controller bindings (`susanoo-input`'s `keybindings.rs`), so
//! only Start needs help from here: RPG Maker opens its menu on B, and Start is
//! sent as the key B is bound to. Everything else a pad can do in the host's
//! own screens (menus, the pad editor) belongs to the host application.

/// Controller button indices, as the engine's bindings number them.
pub mod button {
    pub const A: u8 = 0;
    pub const B: u8 = 1;
    pub const X: u8 = 2;
    pub const Y: u8 = 3;
    pub const START: u8 = 6;
    pub const LEFT_SHOULDER: u8 = 9;
    pub const RIGHT_SHOULDER: u8 = 10;
    pub const DPAD_UP: u8 = 11;
    pub const DPAD_DOWN: u8 = 12;
    pub const DPAD_LEFT: u8 = 13;
    pub const DPAD_RIGHT: u8 = 14;
}

/// Controller axis indices for the left stick.
pub const AXIS_LEFT_X: u8 = 0;
pub const AXIS_LEFT_Y: u8 = 1;

/// Stick travel (out of 32767) that counts as a push: the same threshold
/// mkxp-z uses for the stick in the game (`JAXIS_THRESHOLD`), so a stick that
/// the host learned as a pad is treated alike.
pub const STICK_DEADZONE: i16 = 0x4000;

/// Engine scancode for a pad button the engine does not bind itself.
pub fn engine_scancode(button: u8) -> Option<i32> {
    match button {
        // RPG Maker opens its menu on B (Escape on the keyboard).
        button::START => Some(crate::input::ESCAPE),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn start_opens_the_engine_menu_as_b() {
        assert_eq!(engine_scancode(button::START), Some(crate::input::ESCAPE));
        // The engine binds the rest itself (keybindings.rs).
        assert_eq!(engine_scancode(button::A), None);
        assert_eq!(engine_scancode(button::DPAD_UP), None);
    }
}
