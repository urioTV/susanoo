//! Logical button codes of the RGSS `Input` module.
//!
//! Mirrors `Input::ButtonCode` in `runtime/mkxp-z/src/input/input.h` and the
//! `mapToIndex` table in `input.cpp`.

/// A logical RGSS button (`Input::ButtonCode`).
///
/// The value is kept as a raw `i32`, not an enum: scripts pass arbitrary
/// integers to `Input.press?`, and bindings arriving over the C ABI are not
/// validated by the C++ code either. Codes that do not name a button read the
/// state slot of [`ButtonCode::NONE`] (see [`state_index`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(transparent)]
pub struct ButtonCode(pub i32);

impl ButtonCode {
    /// `Input::None`: "no button". Also the state slot for every unmapped code.
    pub const NONE: Self = Self(0);
    pub const DOWN: Self = Self(2);
    pub const LEFT: Self = Self(4);
    pub const RIGHT: Self = Self(6);
    pub const UP: Self = Self(8);
    pub const A: Self = Self(11);
    pub const B: Self = Self(12);
    pub const C: Self = Self(13);
    pub const X: Self = Self(14);
    pub const Y: Self = Self(15);
    pub const Z: Self = Self(16);
    pub const L: Self = Self(17);
    pub const R: Self = Self(18);
    pub const SHIFT: Self = Self(21);
    pub const CTRL: Self = Self(22);
    pub const ALT: Self = Self(23);
    pub const F5: Self = Self(25);
    pub const F6: Self = Self(26);
    pub const F7: Self = Self(27);
    pub const F8: Self = Self(28);
    pub const F9: Self = Self(29);
    /// Non-standard extensions (`Input::MouseLeft` ...).
    pub const MOUSE_LEFT: Self = Self(38);
    pub const MOUSE_MIDDLE: Self = Self(39);
    pub const MOUSE_RIGHT: Self = Self(40);
    pub const MOUSE_X1: Self = Self(41);
    pub const MOUSE_X2: Self = Self(42);

    /// Whether this code has its own state slot (i.e. is not `NONE`
    /// and not an unmapped value).
    pub fn has_state(self) -> bool {
        state_index(self.0) != 0
    }
}

/// Number of distinct button state slots (`BUTTON_CODE_COUNT` in input.cpp).
pub const BUTTON_CODE_COUNT: usize = 26;

/// `mapToIndex` in input.cpp, indexed by `ButtonCode` value (0..=42).
/// Every unmapped code maps to slot 0.
const MAP_TO_INDEX: [u8; 43] = [
    0, 0, 1, 0, 2, 0, 3, 0, 4, 0, // 0..=9
    0, // 10
    5, 6, 7, 8, 9, 10, 11, 12, // 11..=18 (A..R)
    0, 0, // 19, 20
    13, 14, 15, // 21..=23 (Shift, Ctrl, Alt)
    0,  // 24
    16, 17, 18, 19, 20, // 25..=29 (F5..F9)
    0, 0, 0, 0, 0, 0, 0, 0, // 30..=37
    21, 22, 23, 24, 25, // 38..=42 (mouse)
];

/// `mapToIndex` lookup with `getStateCheck` semantics: codes outside `0..=42`
/// and unmapped codes yield slot 0 (input.cpp:`getStateCheck`).
///
/// The C++ `getState`/`getOldState` helpers index the table without a range
/// check; every code they are called with comes from a validated binding or
/// one of the constants above, so the two behave identically there.
pub fn state_index(code: i32) -> usize {
    usize::try_from(code)
        .ok()
        .and_then(|c| MAP_TO_INDEX.get(c))
        .map_or(0, |&i| usize::from(i))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn map_matches_cpp_table_size() {
        assert_eq!(MAP_TO_INDEX.len(), 43);
        assert_eq!(MAP_TO_INDEX.iter().copied().max(), Some(25));
    }

    #[test]
    fn named_codes_get_distinct_slots() {
        assert_eq!(state_index(ButtonCode::DOWN.0), 1);
        assert_eq!(state_index(ButtonCode::LEFT.0), 2);
        assert_eq!(state_index(ButtonCode::RIGHT.0), 3);
        assert_eq!(state_index(ButtonCode::UP.0), 4);
        assert_eq!(state_index(ButtonCode::A.0), 5);
        assert_eq!(state_index(ButtonCode::R.0), 12);
        assert_eq!(state_index(ButtonCode::SHIFT.0), 13);
        assert_eq!(state_index(ButtonCode::ALT.0), 15);
        assert_eq!(state_index(ButtonCode::F5.0), 16);
        assert_eq!(state_index(ButtonCode::F9.0), 20);
        assert_eq!(state_index(ButtonCode::MOUSE_LEFT.0), 21);
        assert_eq!(state_index(ButtonCode::MOUSE_X2.0), 25);
    }

    #[test]
    fn unmapped_and_out_of_range_codes_share_slot_zero() {
        for code in [0, 1, 3, 5, 7, 9, 10, 19, 20, 24, 30, 37, 43, -1, i32::MAX] {
            assert_eq!(state_index(code), 0, "code {code}");
        }
        assert!(!ButtonCode::NONE.has_state());
        assert!(ButtonCode::C.has_state());
        assert!(!ButtonCode(3).has_state());
    }
}
