//! The per-frame input snapshot the host hands to [`crate::Input::update`].
//!
//! Layout is `repr(C)` and fixed (600 bytes); the deleted C header
//! mirrors it and both sides assert the size and offsets.

use crate::codes::{mouse::BUTTON_SLOTS as MOUSE_BUTTON_SLOTS, pad};
use crate::scancode::NUM_SCANCODES;

/// Pad button slots in the snapshot. Only the first
/// [`pad::BUTTON_COUNT`] (21) are read; the rest is padding for alignment.
pub const PAD_BUTTON_SLOTS: usize = 24;
/// Pad axis slots in the snapshot. Only the first [`pad::AXIS_COUNT`] are read.
pub const PAD_AXIS_SLOTS: usize = 8;

/// Everything the engine reads from the outside world in one frame.
///
/// Byte fields follow the C convention "non-zero means set"; the same
/// truthiness is used by the C++ code (`rawStates[i] && rawStatesOld[i]`).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InputSnapshot {
    /// Scancode state, one byte per scancode (`NUM_SCANCODES`). @0
    pub keys: [u8; NUM_SCANCODES],
    /// Controller button state. @512
    pub pad_buttons: [u8; PAD_BUTTON_SLOTS],
    /// Controller axis values, -32768..=32767. @536
    pub pad_axes: [i16; PAD_AXIS_SLOTS],
    /// Mouse button state indexed by the 1-based button number. @552
    pub mouse_buttons: [u8; MOUSE_BUTTON_SLOTS],
    /// Raw mouse position in window pixels. @584, @588
    pub mouse_x: i32,
    pub mouse_y: i32,
    /// Vertical scroll accumulated since the previous snapshot. The host takes
    /// it once per update (`MkxpzHostInput::devices`, crates/susanoo-app's
    /// `devices.rs`). @592
    pub scroll_v: i32,
    /// Non-zero when the pointer is inside the window. @596
    pub mouse_in_window: u8,
    pub reserved: [u8; 3],
}

impl Default for InputSnapshot {
    fn default() -> Self {
        Self {
            keys: [0; NUM_SCANCODES],
            pad_buttons: [0; PAD_BUTTON_SLOTS],
            pad_axes: [0; PAD_AXIS_SLOTS],
            mouse_buttons: [0; MOUSE_BUTTON_SLOTS],
            mouse_x: 0,
            mouse_y: 0,
            scroll_v: 0,
            mouse_in_window: 0,
            reserved: [0; 3],
        }
    }
}

impl InputSnapshot {
    /// Used by tests and by hosts that keep a snapshot around.
    pub fn key_down(&mut self, scancode: u16) -> &mut Self {
        self.keys[usize::from(scancode)] = 1;
        self
    }

    pub fn pad_down(&mut self, button: u8) -> &mut Self {
        self.pad_buttons[usize::from(button)] = 1;
        self
    }

    pub fn mouse_down(&mut self, button: u8) -> &mut Self {
        self.mouse_buttons[usize::from(button)] = 1;
        self
    }

    /// Sets an axis value (range -32768..=32767).
    pub fn axis(&mut self, axis: u8, value: i16) -> &mut Self {
        self.pad_axes[usize::from(axis)] = value;
        self
    }
}

const _: () = {
    use core::mem::{offset_of, size_of};
    assert!(size_of::<InputSnapshot>() == 600);
    assert!(offset_of!(InputSnapshot, pad_buttons) == 512);
    assert!(offset_of!(InputSnapshot, pad_axes) == 536);
    assert!(offset_of!(InputSnapshot, mouse_buttons) == 552);
    assert!(offset_of!(InputSnapshot, mouse_x) == 584);
    assert!(offset_of!(InputSnapshot, scroll_v) == 592);
    assert!(offset_of!(InputSnapshot, mouse_in_window) == 596);
    assert!(pad::BUTTON_COUNT <= PAD_BUTTON_SLOTS);
    assert!(pad::AXIS_COUNT <= PAD_AXIS_SLOTS);
};
