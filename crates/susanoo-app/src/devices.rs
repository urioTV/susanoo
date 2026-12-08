//! The pad and the mouse as the engine reads them (`Input` in mkxp-z).
//!
//! The engine asks once a frame, in `Input.update`, through
//! `MkxpzHostInput::devices` (see `rgss_input.rs`). The state follows the
//! events the engine's own loop processes: the engine's event hook hands every
//! event the overlay does not take to [`observe`], on the engine's event
//! thread. That is the point where the engine used to update its own copy, so
//! a button goes down, up or away on the same events and frames as before, and
//! an event the overlay consumed never reaches the pad or the mouse.
//!
//! The state is one struct behind a mutex: the event thread writes it, the
//! game thread copies it out once per frame. The lock is held only for those
//! copies, and nothing waits on it in a loop.

use std::sync::Mutex;

use susanoo_input::codes::pad;
use susanoo_input::snapshot::{InputSnapshot, PAD_AXIS_SLOTS, PAD_BUTTON_SLOTS};

use crate::window::{self, MkxpzEvent};

/// Mouse button slots (`MouseState::buttons[32]` in mkxp-z).
const MOUSE_BUTTONS: usize = 32;

/// What the engine kept in its own `ControllerState` and `MouseState`, and
/// the scroll it summed in `verticalScrollDistance`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Devices {
    /// Pad buttons by the engine's numbering; the first 24 slots are kept
    /// (the engine's `MKXPZ_PAD_BUTTONS`), a frame carries only the first 21.
    pad_buttons: [bool; PAD_BUTTON_SLOTS],
    /// Pad axes as the event gave them (an `int` in mkxp-z); a frame carries
    /// the first 6, truncated to 16 bits as the engine did.
    pad_axes: [i32; PAD_AXIS_SLOTS],
    /// Mouse buttons by the engine's numbering (1 is the left one).
    mouse_buttons: [bool; MOUSE_BUTTONS],
    /// Pointer position in window pixels.
    mouse_x: i32,
    mouse_y: i32,
    /// Whether the pointer is inside the window.
    mouse_in_window: bool,
    /// Wheel movement not yet taken by a frame.
    scroll: i32,
}

impl Devices {
    pub const EMPTY: Self = Self {
        pad_buttons: [false; PAD_BUTTON_SLOTS],
        pad_axes: [0; PAD_AXIS_SLOTS],
        mouse_buttons: [false; MOUSE_BUTTONS],
        mouse_x: 0,
        mouse_y: 0,
        mouse_in_window: false,
        scroll: 0,
    };

    /// Records what one engine event means for the pad and the mouse.
    pub fn observe(&mut self, event: &MkxpzEvent) {
        match event.kind {
            window::PAD_DOWN => {
                if let Some(slot) = self.pad_button_slot(event.a) {
                    self.pad_buttons[slot] = true;
                }
            }
            window::PAD_UP => {
                if let Some(slot) = self.pad_button_slot(event.a) {
                    self.pad_buttons[slot] = false;
                }
            }
            window::PAD_AXIS => {
                if let Some(slot) = pad_axis_slot(event.a) {
                    self.pad_axes[slot] = event.b;
                }
            }
            window::MOUSE_DOWN => {
                if let Some(slot) = mouse_button_slot(event.c) {
                    self.mouse_buttons[slot] = true;
                }
            }
            window::MOUSE_UP => {
                if let Some(slot) = mouse_button_slot(event.c) {
                    self.mouse_buttons[slot] = false;
                }
            }
            window::MOUSE_MOTION => {
                self.mouse_x = event.a;
                self.mouse_y = event.b;
            }
            window::MOUSE_WHEEL => self.scroll = self.scroll.wrapping_add(event.b),
            window::WINDOW => match event.a {
                window::WINDOWEVENT_ENTER => self.mouse_in_window = true,
                window::WINDOWEVENT_LEAVE => self.mouse_in_window = false,
                _ => {}
            },
            _ => {}
        }
    }

    /// Lets go of the pad and the mouse buttons (the engine's
    /// `resetInputStates`: focus lost, a resize, a pad removed, a message box).
    /// The pointer and the scroll stay.
    pub fn reset(&mut self) {
        self.pad_buttons = [false; PAD_BUTTON_SLOTS];
        self.pad_axes = [0; PAD_AXIS_SLOTS];
        self.mouse_buttons = [false; MOUSE_BUTTONS];
    }

    /// Whether a pad shows any input: an axis off centre or a button down
    /// (`EventThread::getControllerConnected`).
    pub fn pad_active(&self) -> bool {
        self.pad_axes.iter().any(|axis| *axis != 0) || self.pad_buttons.iter().any(|b| *b)
    }

    /// Fills the frame's pad and mouse fields, and takes the scroll: the
    /// scroll belongs to one frame. The keys are not touched.
    pub fn take_frame(&mut self, out: &mut InputSnapshot) {
        out.pad_buttons = [0; PAD_BUTTON_SLOTS];
        for (dst, src) in out
            .pad_buttons
            .iter_mut()
            .zip(&self.pad_buttons)
            .take(pad::BUTTON_COUNT)
        {
            *dst = u8::from(*src);
        }
        out.pad_axes = [0; PAD_AXIS_SLOTS];
        for (dst, src) in out
            .pad_axes
            .iter_mut()
            .zip(&self.pad_axes)
            .take(pad::AXIS_COUNT)
        {
            // Truncated like the engine's `(int16_t)` cast.
            *dst = *src as i16;
        }
        for (dst, src) in out.mouse_buttons.iter_mut().zip(&self.mouse_buttons) {
            *dst = u8::from(*src);
        }
        out.mouse_x = self.mouse_x;
        out.mouse_y = self.mouse_y;
        out.mouse_in_window = u8::from(self.mouse_in_window);
        out.scroll_v = std::mem::take(&mut self.scroll);
    }

    fn pad_button_slot(&self, button: i32) -> Option<usize> {
        usize::try_from(button)
            .ok()
            .filter(|slot| *slot < PAD_BUTTON_SLOTS)
    }
}

fn pad_axis_slot(axis: i32) -> Option<usize> {
    usize::try_from(axis)
        .ok()
        .filter(|slot| *slot < PAD_AXIS_SLOTS)
}

fn mouse_button_slot(button: i32) -> Option<usize> {
    usize::try_from(button)
        .ok()
        .filter(|slot| *slot < MOUSE_BUTTONS)
}

static DEVICES: Mutex<Devices> = Mutex::new(Devices::EMPTY);

fn with_devices<R>(action: impl FnOnce(&mut Devices) -> R) -> R {
    let mut guard = DEVICES.lock().unwrap_or_else(|poison| poison.into_inner());
    action(&mut guard)
}

/// Records what an engine event means for the pad and the mouse. Called on the
/// engine's event thread for each event the overlay leaves to the engine.
pub fn observe(event: &MkxpzEvent) {
    with_devices(|devices| devices.observe(event));
}

/// `MkxpzHostInput::devices`: fills the pad and mouse fields of `out`.
///
/// # Safety
/// `out` must be null or point to a writable `InputSnapshot`.
pub unsafe extern "C" fn devices_hook(out: *mut InputSnapshot) {
    // SAFETY: the caller passes its frame snapshot (see above).
    let Some(out) = (unsafe { out.as_mut() }) else {
        return;
    };
    with_devices(|devices| devices.take_frame(out));
}

/// `MkxpzHostInput::padActive`: nonzero while a pad shows any input.
pub extern "C" fn pad_active_hook() -> u8 {
    u8::from(with_devices(|devices| devices.pad_active()))
}

/// `MkxpzHostInput::resetDevices`: lets go of the pad and mouse buttons.
pub extern "C" fn reset_hook() {
    with_devices(Devices::reset);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(kind: i32, a: i32, b: i32, c: i32) -> MkxpzEvent {
        MkxpzEvent {
            kind,
            a,
            b,
            c,
            ..MkxpzEvent::default()
        }
    }

    fn frame(devices: &mut Devices) -> InputSnapshot {
        let mut out = InputSnapshot::default();
        devices.take_frame(&mut out);
        out
    }

    #[test]
    fn a_pad_button_is_down_from_its_press_to_its_release() {
        let mut d = Devices::EMPTY;
        d.observe(&event(window::PAD_DOWN, 1, 0, 0));
        assert_eq!(frame(&mut d).pad_buttons[1], 1);
        assert_eq!(frame(&mut d).pad_buttons[1], 1, "held until released");
        d.observe(&event(window::PAD_UP, 1, 0, 0));
        assert_eq!(frame(&mut d).pad_buttons[1], 0);
    }

    #[test]
    fn pad_buttons_out_of_the_engine_range_are_ignored() {
        let mut d = Devices::EMPTY;
        d.observe(&event(window::PAD_DOWN, -1, 0, 0));
        d.observe(&event(window::PAD_DOWN, 24, 0, 0));
        // 21..24 are kept by the engine but not carried in a frame.
        d.observe(&event(window::PAD_DOWN, 22, 0, 0));
        let out = frame(&mut d);
        assert!(out.pad_buttons.iter().all(|b| *b == 0));
        assert!(d.pad_active(), "slot 22 is kept, so the pad is active");
    }

    #[test]
    fn an_axis_is_carried_as_the_engine_truncated_it() {
        let mut d = Devices::EMPTY;
        d.observe(&event(window::PAD_AXIS, 0, -20_000, 0));
        d.observe(&event(window::PAD_AXIS, 5, 1234, 0));
        // Axis 6 and 7 are not in a frame.
        d.observe(&event(window::PAD_AXIS, 6, 999, 0));
        let out = frame(&mut d);
        assert_eq!(out.pad_axes[0], -20_000);
        assert_eq!(out.pad_axes[5], 1234);
        assert_eq!(out.pad_axes[6], 0);
        assert_eq!(out.pad_axes[7], 0);

        // 65536 truncates to 0 in 16 bits, as (int16_t) did.
        d.observe(&event(window::PAD_AXIS, 2, 65_536, 0));
        assert_eq!(frame(&mut d).pad_axes[2], 0);
        assert!(
            d.pad_active(),
            "the engine saw a nonzero axis and still does"
        );
    }

    #[test]
    fn a_mouse_button_uses_the_button_number() {
        let mut d = Devices::EMPTY;
        d.observe(&event(window::MOUSE_DOWN, 10, 20, 1));
        let out = frame(&mut d);
        assert_eq!(out.mouse_buttons[1], 1);
        assert_eq!(out.mouse_buttons[0], 0, "slot 0 is not a button");
        d.observe(&event(window::MOUSE_UP, 10, 20, 1));
        assert_eq!(frame(&mut d).mouse_buttons[1], 0);
        d.observe(&event(window::MOUSE_DOWN, 0, 0, 32));
        assert!(frame(&mut d).mouse_buttons.iter().all(|b| *b == 0));
    }

    #[test]
    fn the_pointer_follows_the_motion_and_the_window_enter_and_leave() {
        let mut d = Devices::EMPTY;
        assert_eq!(frame(&mut d).mouse_in_window, 0);
        d.observe(&event(window::WINDOW, window::WINDOWEVENT_ENTER, 0, 0));
        d.observe(&event(window::MOUSE_MOTION, 300, 150, 0));
        let out = frame(&mut d);
        assert_eq!(
            (out.mouse_x, out.mouse_y, out.mouse_in_window),
            (300, 150, 1)
        );
        d.observe(&event(window::WINDOW, window::WINDOWEVENT_LEAVE, 0, 0));
        assert_eq!(frame(&mut d).mouse_in_window, 0);
        assert_eq!(frame(&mut d).mouse_x, 300, "the last position stays");
    }

    #[test]
    fn the_scroll_is_taken_once_per_frame() {
        let mut d = Devices::EMPTY;
        d.observe(&event(window::MOUSE_WHEEL, 0, 2, 0));
        d.observe(&event(window::MOUSE_WHEEL, 0, -1, 0));
        assert_eq!(frame(&mut d).scroll_v, 1);
        assert_eq!(frame(&mut d).scroll_v, 0);
    }

    #[test]
    fn reset_lets_go_of_the_buttons_and_keeps_the_pointer_and_scroll() {
        let mut d = Devices::EMPTY;
        d.observe(&event(window::PAD_DOWN, 0, 0, 0));
        d.observe(&event(window::PAD_AXIS, 1, 30_000, 0));
        d.observe(&event(window::MOUSE_DOWN, 0, 0, 1));
        d.observe(&event(window::MOUSE_MOTION, 7, 8, 0));
        d.observe(&event(window::MOUSE_WHEEL, 0, 3, 0));
        d.reset();
        assert!(!d.pad_active());
        let out = frame(&mut d);
        assert_eq!(out.pad_buttons[0], 0);
        assert_eq!(out.pad_axes[1], 0);
        assert_eq!(out.mouse_buttons[1], 0);
        assert_eq!((out.mouse_x, out.mouse_y), (7, 8));
        assert_eq!(out.scroll_v, 3);
    }

    #[test]
    fn pad_active_sees_any_axis_or_button() {
        let mut d = Devices::EMPTY;
        assert!(!d.pad_active());
        d.observe(&event(window::PAD_AXIS, 3, -1, 0));
        assert!(d.pad_active());
        d.reset();
        d.observe(&event(window::PAD_DOWN, 23, 0, 0));
        assert!(d.pad_active(), "a button past the frame's 21 still counts");
    }

    #[test]
    fn a_frame_keeps_the_keys_it_was_given() {
        let mut d = Devices::EMPTY;
        let mut out = InputSnapshot::default();
        out.keys[4] = 1;
        d.observe(&event(window::PAD_DOWN, 0, 0, 0));
        d.take_frame(&mut out);
        assert_eq!(out.keys[4], 1);
        assert_eq!(out.pad_buttons[0], 1);
    }

    #[test]
    fn the_global_state_is_shared_by_observe_and_the_frame_hook() {
        observe(&event(window::MOUSE_MOTION, 11, 12, 0));
        let mut out = InputSnapshot::default();
        // SAFETY: `out` is a valid, writable snapshot.
        unsafe { devices_hook(&mut out) };
        assert_eq!((out.mouse_x, out.mouse_y), (11, 12));
        // SAFETY: a null snapshot is ignored.
        unsafe { devices_hook(std::ptr::null_mut()) };
    }
}
