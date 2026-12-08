//! Windows virtual-key -> scancode table.
//!
//! GENERATED from `vKeyToScancode` in runtime/mkxp-z/src/input/input.cpp (141
//! entries, sorted by virtual key here for binary search). Virtual keys absent
//! from this table map to scancode 0 (`scancode::UNKNOWN`) in the C++
//! `operator[]` lookup; see `input.rs`.

use crate::scancode;

/// `(virtual key, scancode)` pairs, sorted by virtual key.
pub(crate) const VK_TO_SCANCODE: &[(u8, u16)] = &[
    (0x03, scancode::CANCEL),       // CANCEL
    (0x08, scancode::BACKSPACE),    // BACKSPACE
    (0x09, scancode::TAB),          // TAB
    (0x0c, scancode::CLEAR),        // CLEAR
    (0x0d, scancode::RETURN),       // RETURN
    (0x13, scancode::PAUSE),        // PAUSE
    (0x14, scancode::CAPSLOCK),     // CAPSLOCK
    (0x1b, scancode::ESCAPE),       // ESCAPE
    (0x20, scancode::SPACE),        // SPACE
    (0x21, scancode::PAGEUP),       // PAGEUP
    (0x22, scancode::PAGEDOWN),     // PAGEDOWN
    (0x23, scancode::END),          // END
    (0x24, scancode::HOME),         // HOME
    (0x25, scancode::LEFT),         // LEFT
    (0x26, scancode::UP),           // UP
    (0x27, scancode::RIGHT),        // RIGHT
    (0x28, scancode::DOWN),         // DOWN
    (0x29, scancode::SELECT),       // SELECT
    (0x2b, scancode::EXECUTE),      // EXECUTE
    (0x2c, scancode::PRINTSCREEN),  // PRINTSCREEN
    (0x2d, scancode::INSERT),       // INSERT
    (0x2e, scancode::DELETE),       // DELETE
    (0x2f, scancode::HELP),         // HELP
    (0x30, scancode::NUM_0),        // 0
    (0x31, scancode::NUM_1),        // 1
    (0x32, scancode::NUM_2),        // 2
    (0x33, scancode::NUM_3),        // 3
    (0x34, scancode::NUM_4),        // 4
    (0x35, scancode::NUM_5),        // 5
    (0x36, scancode::NUM_6),        // 6
    (0x37, scancode::NUM_7),        // 7
    (0x38, scancode::NUM_8),        // 8
    (0x39, scancode::NUM_9),        // 9
    (0x41, scancode::A),            // A
    (0x42, scancode::B),            // B
    (0x43, scancode::C),            // C
    (0x44, scancode::D),            // D
    (0x45, scancode::E),            // E
    (0x46, scancode::F),            // F
    (0x47, scancode::G),            // G
    (0x48, scancode::H),            // H
    (0x49, scancode::I),            // I
    (0x4a, scancode::J),            // J
    (0x4b, scancode::K),            // K
    (0x4c, scancode::L),            // L
    (0x4d, scancode::M),            // M
    (0x4e, scancode::N),            // N
    (0x4f, scancode::O),            // O
    (0x50, scancode::P),            // P
    (0x51, scancode::Q),            // Q
    (0x52, scancode::R),            // R
    (0x53, scancode::S),            // S
    (0x54, scancode::T),            // T
    (0x55, scancode::U),            // U
    (0x56, scancode::V),            // V
    (0x57, scancode::W),            // W
    (0x58, scancode::X),            // X
    (0x59, scancode::Y),            // Y
    (0x5a, scancode::Z),            // Z
    (0x5b, scancode::LGUI),         // LGUI
    (0x5c, scancode::RGUI),         // RGUI
    (0x5d, scancode::APPLICATION),  // APPLICATION
    (0x5f, scancode::SLEEP),        // SLEEP
    (0x60, scancode::KP_0),         // KP_0
    (0x61, scancode::KP_1),         // KP_1
    (0x62, scancode::KP_2),         // KP_2
    (0x63, scancode::KP_3),         // KP_3
    (0x64, scancode::KP_4),         // KP_4
    (0x65, scancode::KP_5),         // KP_5
    (0x66, scancode::KP_6),         // KP_6
    (0x67, scancode::KP_7),         // KP_7
    (0x68, scancode::KP_8),         // KP_8
    (0x69, scancode::KP_9),         // KP_9
    (0x6a, scancode::KP_MULTIPLY),  // KP_MULTIPLY
    (0x6b, scancode::KP_PLUS),      // KP_PLUS
    (0x6c, scancode::RETURN),       // RETURN
    (0x6d, scancode::KP_MINUS),     // KP_MINUS
    (0x6e, scancode::KP_DECIMAL),   // KP_DECIMAL
    (0x6f, scancode::KP_DIVIDE),    // KP_DIVIDE
    (0x70, scancode::F1),           // F1
    (0x71, scancode::F2),           // F2
    (0x72, scancode::F3),           // F3
    (0x73, scancode::F4),           // F4
    (0x74, scancode::F5),           // F5
    (0x75, scancode::F6),           // F6
    (0x76, scancode::F7),           // F7
    (0x77, scancode::F8),           // F8
    (0x78, scancode::F9),           // F9
    (0x79, scancode::F10),          // F10
    (0x7a, scancode::F11),          // F11
    (0x7b, scancode::F12),          // F12
    (0x7c, scancode::F13),          // F13
    (0x7d, scancode::F14),          // F14
    (0x7e, scancode::F15),          // F15
    (0x7f, scancode::F16),          // F16
    (0x80, scancode::F17),          // F17
    (0x81, scancode::F18),          // F18
    (0x82, scancode::F19),          // F19
    (0x83, scancode::F20),          // F20
    (0x84, scancode::F21),          // F21
    (0x85, scancode::F22),          // F22
    (0x86, scancode::F23),          // F23
    (0x87, scancode::F24),          // F24
    (0x90, scancode::NUMLOCKCLEAR), // NUMLOCKCLEAR
    (0x91, scancode::SCROLLLOCK),   // SCROLLLOCK
    (0xa0, scancode::LSHIFT),       // LSHIFT
    (0xa1, scancode::RSHIFT),       // RSHIFT
    (0xa2, scancode::LCTRL),        // LCTRL
    (0xa3, scancode::RCTRL),        // RCTRL
    (0xa4, scancode::LALT),         // LALT
    (0xa5, scancode::RALT),         // RALT
    (0xa6, scancode::AC_BACK),      // AC_BACK
    (0xa7, scancode::AC_FORWARD),   // AC_FORWARD
    (0xa8, scancode::AC_REFRESH),   // AC_REFRESH
    (0xa9, scancode::AC_STOP),      // AC_STOP
    (0xaa, scancode::AC_SEARCH),    // AC_SEARCH
    (0xac, scancode::AC_HOME),      // AC_HOME
    (0xad, scancode::AUDIOMUTE),    // AUDIOMUTE
    (0xae, scancode::VOLUMEDOWN),   // VOLUMEDOWN
    (0xaf, scancode::VOLUMEUP),     // VOLUMEUP
    (0xb0, scancode::AUDIONEXT),    // AUDIONEXT
    (0xb1, scancode::AUDIOPREV),    // AUDIOPREV
    (0xb2, scancode::AUDIOSTOP),    // AUDIOSTOP
    (0xb3, scancode::AUDIOPLAY),    // AUDIOPLAY
    (0xb4, scancode::MAIL),         // MAIL
    (0xb5, scancode::MEDIASELECT),  // MEDIASELECT
    (0xba, scancode::SEMICOLON),    // SEMICOLON
    (0xbb, scancode::EQUALS),       // EQUALS
    (0xbc, scancode::COMMA),        // COMMA
    (0xbd, scancode::MINUS),        // MINUS
    (0xbe, scancode::PERIOD),       // PERIOD
    (0xbf, scancode::SLASH),        // SLASH
    (0xc0, scancode::GRAVE),        // GRAVE
    (0xdb, scancode::LEFTBRACKET),  // LEFTBRACKET
    (0xdc, scancode::BACKSLASH),    // BACKSLASH
    (0xdd, scancode::RIGHTBRACKET), // RIGHTBRACKET
    (0xde, scancode::APOSTROPHE),   // APOSTROPHE
    (0xf7, scancode::CRSEL),        // CRSEL
    (0xf8, scancode::EXSEL),        // EXSEL
    (0xfa, scancode::AUDIOPLAY),    // AUDIOPLAY
    (0xfe, scancode::CLEAR),        // CLEAR
];

/// `vKeyToScancode[code]` as the C++ code reads it: `operator[]` on a missing
/// key yields 0, which is `scancode::UNKNOWN` (input.cpp:`getStateRaw`,
/// `repeatcount`, `repeatTimeEx`). The `try/catch` around these lookups never
/// fires: `operator[]` does not throw.
pub(crate) fn vk_to_scancode_or_unknown(code: i32) -> i32 {
    let Ok(vk) = u8::try_from(code) else {
        return i32::from(scancode::UNKNOWN);
    };
    VK_TO_SCANCODE
        .binary_search_by_key(&vk, |&(key, _)| key)
        .map_or(i32::from(scancode::UNKNOWN), |i| {
            i32::from(VK_TO_SCANCODE[i].1)
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_is_sorted_and_unique() {
        assert_eq!(VK_TO_SCANCODE.len(), 141);
        assert!(VK_TO_SCANCODE.windows(2).all(|w| w[0].0 < w[1].0));
    }

    #[test]
    fn letters_digits_and_specials() {
        assert_eq!(vk_to_scancode_or_unknown(0x41), 4); // 'A'
        assert_eq!(vk_to_scancode_or_unknown(0x5a), 29); // 'Z'
        assert_eq!(vk_to_scancode_or_unknown(0x30), 39); // '0' -> scancode::NUM_0
        assert_eq!(vk_to_scancode_or_unknown(0x0d), 40); // RETURN
        assert_eq!(vk_to_scancode_or_unknown(0x6c), 40); // SEPARATOR -> RETURN
        assert_eq!(vk_to_scancode_or_unknown(0xfe), 156); // CLEAR
    }

    #[test]
    fn unmapped_and_negative_codes_yield_unknown() {
        // 0x07 is undefined in the C++ table; operator[] inserts 0.
        assert_eq!(vk_to_scancode_or_unknown(0x07), 0);
        // Special VK codes are NOT in the table either (handled in getStateRaw).
        assert_eq!(vk_to_scancode_or_unknown(0x10), 0);
        assert_eq!(vk_to_scancode_or_unknown(0x11), 0);
        assert_eq!(vk_to_scancode_or_unknown(0x12), 0);
        assert_eq!(vk_to_scancode_or_unknown(-1), 0);
        assert_eq!(vk_to_scancode_or_unknown(4096), 0);
    }
}
