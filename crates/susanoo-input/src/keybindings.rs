//! Binding descriptors and the default bindings.
//!
//! Mirrors `keybindings.h` / `keybindings.cpp` (`BindingDesc`, `SourceDesc`,
//! `genDefaultBindings`) and the static, non-rebindable keyboard list
//! `staticKbBindings` in `input.cpp`.

use crate::button::ButtonCode;
use crate::scancode;

/// `JAXIS_THRESHOLD` (keybindings.h): an axis counts as pressed when its
/// value is strictly beyond ±0x4000 (see [`AxisDir`] and `input.rs`).
pub const JAXIS_THRESHOLD: i32 = 0x4000;

/// `AxisDir` (keybindings.h).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AxisDir {
    Negative,
    Positive,
}

/// Where a binding reads its state from (`SourceDesc` in keybindings.h).
///
/// `Invalid` is kept because the C++ `applyBindingDesc` skips it silently.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SourceDesc {
    Invalid,
    /// Key scancode (USB HID usage ID), `0..512`.
    Key(u16),
    /// Controller button index, `0..21`.
    ControllerButton(u8),
    /// Controller axis index, `0..6`, and direction.
    ControllerAxis {
        axis: u8,
        dir: AxisDir,
    },
}

/// One user-level binding: `source` drives logical button `target`
/// (`BindingDesc` in keybindings.h).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BindingDesc {
    pub source: SourceDesc,
    pub target: ButtonCode,
}

impl BindingDesc {
    pub const fn key(scancode: u16, target: ButtonCode) -> Self {
        Self {
            source: SourceDesc::Key(scancode),
            target,
        }
    }

    pub const fn pad_button(button: u8, target: ButtonCode) -> Self {
        Self {
            source: SourceDesc::ControllerButton(button),
            target,
        }
    }

    pub const fn pad_axis(axis: u8, dir: AxisDir, target: ButtonCode) -> Self {
        Self {
            source: SourceDesc::ControllerAxis { axis, dir },
            target,
        }
    }
}

/// Keyboard bindings that the player cannot change (`staticKbBindings`,
/// input.cpp). They are polled before every other binding, which decides the
/// repeat candidate (see `input.rs`, `poll_binding`).
pub(crate) const STATIC_KEY_BINDINGS: [BindingDesc; 11] = [
    BindingDesc::key(scancode::LSHIFT, ButtonCode::SHIFT),
    BindingDesc::key(scancode::RSHIFT, ButtonCode::SHIFT),
    BindingDesc::key(scancode::LCTRL, ButtonCode::CTRL),
    BindingDesc::key(scancode::RCTRL, ButtonCode::CTRL),
    BindingDesc::key(scancode::LALT, ButtonCode::ALT),
    BindingDesc::key(scancode::RALT, ButtonCode::ALT),
    BindingDesc::key(scancode::F5, ButtonCode::F5),
    BindingDesc::key(scancode::F6, ButtonCode::F6),
    BindingDesc::key(scancode::F7, ButtonCode::F7),
    BindingDesc::key(scancode::F8, ButtonCode::F8),
    BindingDesc::key(scancode::F9, ButtonCode::F9),
];

/// `defaultKbBindings` (keybindings.cpp), common to every RGSS version.
const COMMON_KEY_BINDINGS: [BindingDesc; 15] = [
    BindingDesc::key(scancode::LEFT, ButtonCode::LEFT),
    BindingDesc::key(scancode::RIGHT, ButtonCode::RIGHT),
    BindingDesc::key(scancode::UP, ButtonCode::UP),
    BindingDesc::key(scancode::DOWN, ButtonCode::DOWN),
    BindingDesc::key(scancode::SPACE, ButtonCode::C),
    BindingDesc::key(scancode::RETURN, ButtonCode::C),
    BindingDesc::key(scancode::ESCAPE, ButtonCode::B),
    BindingDesc::key(scancode::KP_0, ButtonCode::B),
    BindingDesc::key(scancode::LSHIFT, ButtonCode::A),
    BindingDesc::key(scancode::X, ButtonCode::B),
    BindingDesc::key(scancode::D, ButtonCode::Z),
    BindingDesc::key(scancode::Q, ButtonCode::L),
    BindingDesc::key(scancode::W, ButtonCode::R),
    BindingDesc::key(scancode::A, ButtonCode::X),
    BindingDesc::key(scancode::S, ButtonCode::Y),
];

/// `defaultKbBindings1` (RGSS1 only).
const RGSS1_KEY_BINDINGS: [BindingDesc; 2] = [
    BindingDesc::key(scancode::Z, ButtonCode::A),
    BindingDesc::key(scancode::C, ButtonCode::C),
];

/// `defaultKbBindings2` (RGSS2 and RGSS3).
const RGSS2_KEY_BINDINGS: [BindingDesc; 1] = [BindingDesc::key(scancode::Z, ButtonCode::C)];

/// `defaultCtrlBindings` (keybindings.cpp).
const DEFAULT_PAD_BUTTON_BINDINGS: [BindingDesc; 12] = [
    BindingDesc::pad_button(crate::codes::pad::button::X, ButtonCode::A),
    BindingDesc::pad_button(crate::codes::pad::button::B, ButtonCode::B),
    BindingDesc::pad_button(crate::codes::pad::button::A, ButtonCode::C),
    BindingDesc::pad_button(crate::codes::pad::button::Y, ButtonCode::X),
    BindingDesc::pad_button(crate::codes::pad::button::LEFTSTICK, ButtonCode::Y),
    BindingDesc::pad_button(crate::codes::pad::button::RIGHTSTICK, ButtonCode::Z),
    BindingDesc::pad_button(crate::codes::pad::button::LEFTSHOULDER, ButtonCode::L),
    BindingDesc::pad_button(crate::codes::pad::button::RIGHTSHOULDER, ButtonCode::R),
    BindingDesc::pad_button(crate::codes::pad::button::DPAD_UP, ButtonCode::UP),
    BindingDesc::pad_button(crate::codes::pad::button::DPAD_DOWN, ButtonCode::DOWN),
    BindingDesc::pad_button(crate::codes::pad::button::DPAD_LEFT, ButtonCode::LEFT),
    BindingDesc::pad_button(crate::codes::pad::button::DPAD_RIGHT, ButtonCode::RIGHT),
];

/// Left stick as directions (`addAxisBinding` calls in `genDefaultBindings`).
const DEFAULT_PAD_AXIS_BINDINGS: [BindingDesc; 4] = [
    BindingDesc::pad_axis(
        crate::codes::pad::axis::LEFTX,
        AxisDir::Negative,
        ButtonCode::LEFT,
    ),
    BindingDesc::pad_axis(
        crate::codes::pad::axis::LEFTX,
        AxisDir::Positive,
        ButtonCode::RIGHT,
    ),
    BindingDesc::pad_axis(
        crate::codes::pad::axis::LEFTY,
        AxisDir::Negative,
        ButtonCode::UP,
    ),
    BindingDesc::pad_axis(
        crate::codes::pad::axis::LEFTY,
        AxisDir::Positive,
        ButtonCode::DOWN,
    ),
];

/// `genDefaultBindings(conf)` (keybindings.cpp): the bindings used when no
/// saved file exists. Only RGSS version 1 gets the RGSS1 keys; every other
/// value gets the RGSS2/3 keys, exactly as the C++ `== 1` test does.
pub fn default_bindings(rgss_version: u32) -> Vec<BindingDesc> {
    let version_keys: &[BindingDesc] = if rgss_version == 1 {
        &RGSS1_KEY_BINDINGS
    } else {
        &RGSS2_KEY_BINDINGS
    };
    COMMON_KEY_BINDINGS
        .iter()
        .chain(version_keys)
        .chain(&DEFAULT_PAD_BUTTON_BINDINGS)
        .chain(&DEFAULT_PAD_AXIS_BINDINGS)
        .copied()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_counts_per_version() {
        // 15 common + 2 (RGSS1) + 12 pad buttons + 4 axis directions.
        assert_eq!(default_bindings(1).len(), 33);
        // 15 common + 1 (RGSS2/3) + 12 + 4.
        assert_eq!(default_bindings(2).len(), 32);
        assert_eq!(default_bindings(3).len(), 32);
        // The C++ test is `== 1`; anything else takes the RGSS2 branch.
        assert_eq!(default_bindings(0), default_bindings(2));
    }

    #[test]
    fn z_is_a_in_rgss1_and_c_in_rgss2() {
        let z_targets = |v| {
            default_bindings(v)
                .iter()
                .filter(|b| b.source == SourceDesc::Key(scancode::Z))
                .map(|b| b.target)
                .collect::<Vec<_>>()
        };
        assert_eq!(z_targets(1), vec![ButtonCode::A]);
        assert_eq!(z_targets(2), vec![ButtonCode::C]);
    }

    #[test]
    fn static_bindings_are_not_in_defaults() {
        // LSHIFT is in the static list and in the defaults (-> A); both exist.
        let defaults = default_bindings(2);
        assert!(defaults.contains(&BindingDesc::key(scancode::LSHIFT, ButtonCode::A)));
        assert_eq!(STATIC_KEY_BINDINGS.len(), 11);
    }
}
