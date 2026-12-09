//! The headless device tables the production RGSS classes ask the engine for.
//!
//! The native engine answers these from the renderer, the mixer and the pad.
//! This guest answers from counters and a key set the host supplies per frame,
//! so the production classes (`Graphics`, `Input`, `Sprite`, `Viewport`, ...)
//! run unchanged in WASM. A later device layer replaces these bodies with host
//! calls; the tables themselves do not change.

use std::ffi::{c_char, c_int};
use std::sync::atomic::{AtomicI32, AtomicU32, Ordering};

use susanoo_ruby::engine_module::RubyFailure;
use susanoo_ruby::graphics::{self, EngineRubyGraphics, op};
use susanoo_ruby::input::{self, EngineInput};

/// The held buttons of the current frame, as `Input`'s button codes bit set.
static BUTTONS: AtomicU32 = AtomicU32::new(0);
static FRAME_COUNT: AtomicI32 = AtomicI32::new(0);
static FRAME_RATE: AtomicI32 = AtomicI32::new(40);

/// The buttons of the next frame (the host's `step` argument).
pub fn set_buttons(bits: u32) {
    BUTTONS.store(bits, Ordering::Relaxed);
}

fn held(code: c_int) -> bool {
    code > 0 && code < 32 && BUTTONS.load(Ordering::Relaxed) & (1 << code) != 0
}

unsafe extern "C" fn graphics_call(
    operation: i32,
    _a: f64,
    _b: f64,
    _c: f64,
    _name: *const c_char,
    out: *mut f64,
    _failure: *mut RubyFailure,
) -> c_int {
    if !out.is_null() {
        // SAFETY: the caller passed a writable double (the class's own slot).
        unsafe { *out = 0.0 };
    }
    match operation {
        op::UPDATE => {
            FRAME_COUNT.fetch_add(1, Ordering::Relaxed);
        }
        op::WIDTH | op::HEIGHT | op::DISPLAY_WIDTH | op::DISPLAY_HEIGHT => {
            if !out.is_null() {
                // SAFETY: as above.
                unsafe {
                    *out = if operation == op::WIDTH || operation == op::DISPLAY_WIDTH {
                        640.0
                    } else {
                        480.0
                    }
                };
            }
        }
        op::DELTA | op::AVERAGE_FRAME_RATE => {
            if !out.is_null() {
                // SAFETY: as above.
                unsafe {
                    *out = if operation == op::DELTA {
                        1.0 / 40.0
                    } else {
                        40.0
                    }
                };
            }
        }
        op::GET_PROPERTY => {
            if !out.is_null() {
                // SAFETY: as above.
                unsafe {
                    *out = match _a as i32 {
                        graphics::property::FRAME_RATE => FRAME_RATE.load(Ordering::Relaxed) as f64,
                        graphics::property::FRAME_COUNT => {
                            FRAME_COUNT.load(Ordering::Relaxed) as f64
                        }
                        _ => 0.0,
                    }
                };
            }
        }
        op::SET_PROPERTY => {
            if _a as i32 == graphics::property::FRAME_RATE {
                FRAME_RATE.store(_b as i32, Ordering::Relaxed);
            }
        }
        _ => {}
    }
    0
}

pub static GUEST_GRAPHICS: EngineRubyGraphics = EngineRubyGraphics {
    call: graphics_call,
};

unsafe extern "C" fn input_update() -> c_int {
    0
}

unsafe extern "C" fn input_delta() -> f64 {
    1.0 / 40.0
}

unsafe extern "C" fn pressed(code: c_int) -> c_int {
    i32::from(held(code))
}

unsafe extern "C" fn repeated(code: c_int) -> c_int {
    i32::from(held(code))
}

unsafe extern "C" fn released(_code: c_int) -> c_int {
    0
}

unsafe extern "C" fn count(code: c_int) -> u32 {
    u32::from(held(code))
}

unsafe extern "C" fn repeat_time(_code: c_int) -> f64 {
    0.4
}

unsafe extern "C" fn key_repeat_time(_code: c_int, _press: c_int) -> f64 {
    0.4
}

unsafe extern "C" fn repeat_count(_code: c_int) -> u32 {
    0
}

unsafe extern "C" fn text_mode() -> c_int {
    0
}

unsafe extern "C" fn set_text_mode(_mode: c_int) -> c_int {
    0
}

unsafe extern "C" fn clipboard_get() -> c_int {
    0
}

unsafe extern "C" fn clipboard_set(_text: *const c_char) -> c_int {
    0
}

unsafe extern "C" fn rgss_version() -> c_int {
    3
}

unsafe extern "C" fn key_pressed(_code: c_int, _press: c_int) -> c_int {
    0
}

unsafe extern "C" fn key_count(_code: c_int, _press: c_int) -> u32 {
    0
}

unsafe extern "C" fn scancode_of(_name: *const c_char) -> c_int {
    0
}

unsafe extern "C" fn dir4() -> c_int {
    // Down 2, left 4, right 6, up 8, as `Input::dir4`.
    for (code, answer) in [(2, 2), (4, 4), (6, 6), (8, 8)] {
        if held(code) {
            return answer;
        }
    }
    0
}

unsafe extern "C" fn dir8() -> c_int {
    // SAFETY: no arguments; the button set is a static.
    unsafe { dir4() }
}

unsafe extern "C" fn zero() -> c_int {
    0
}

unsafe extern "C" fn no_pointer(_size: *mut usize) -> *const u8 {
    std::ptr::null()
}

unsafe extern "C" fn no_axes(_size: *mut usize) -> *const i16 {
    std::ptr::null()
}

unsafe extern "C" fn no_name() -> *const c_char {
    c"".as_ptr()
}

unsafe extern "C" fn axis(_index: c_int) -> i16 {
    0
}

unsafe extern "C" fn pressed_ex(code: c_int) -> c_int {
    i32::from(held(code))
}

pub static GUEST_INPUT: EngineInput = EngineInput {
    update: input_update,
    delta: input_delta,
    button_pressed: pressed,
    button_triggered: pressed,
    button_repeated: repeated,
    button_released: released,
    button_count: count,
    button_repeat_time: repeat_time,
    key_pressed: key_pressed,
    key_triggered: key_pressed,
    key_repeated: key_pressed,
    key_released: key_pressed,
    key_count: key_count,
    key_repeat_time,
    controller_released_ex: pressed_ex,
    controller_triggered_ex: pressed_ex,
    controller_repeated_ex: pressed_ex,
    controller_repeat_count: repeat_count,
    controller_repeat_time: repeat_time,
    text_input_mode: text_mode,
    set_text_input_mode: set_text_mode,
    take_text: no_name,
    clipboard_get,
    clipboard_set,
    error: no_name,
    rgss_version,
    scancode_of,
    controller_button_of: scancode_of,
    dir4,
    dir8,
    mouse_x: zero,
    mouse_y: zero,
    scroll_v: zero,
    mouse_in_window: zero,
    raw_key_states: no_pointer,
    raw_button_states: no_pointer,
    raw_axes: no_axes,
    controller_connected: zero,
    controller_name: no_name,
    controller_power_level: zero,
    controller_axis: axis,
    controller_pressed_ex: pressed_ex,
};


/// Installs the tables the classes read while they are defined.
pub fn install() {
    graphics::install(&GUEST_GRAPHICS);
    input::install(&GUEST_INPUT);
}


