//! The RGSS `Input` module, kept by the host.
//!
//! This is the engine's `input/input.cpp`, `input-ruby.cpp` and
//! `keybindings.cpp` moved here. The state is `susanoo_input::Input`: presses,
//! triggers, repeats and releases, counts, repeat times and the 4- and 8-way
//! directions are decided there. Each frame it is fed the keyboard (the
//! `keys` hook, `crate::input`) and the pad and the mouse (`crate::devices`).
//! What the engine owns and this module reads through
//! [`EngineSharedInput`] (`mkxpz_engine_shared_input`, susanoo-host.cpp): the
//! shutdown check, the run time, the window mapping of the mouse and the text
//! buffer.
//!
//! Two tables reach it. [`HOST_INPUT`] (`MkxpzHostInput`) is what the engine's
//! C++ calls: the object's creation, the key bindings, the repeat timing, the
//! movie's skip and the device reset. [`RUBY_TABLE`] is what the Ruby module
//! calls (`susanoo_ruby::input`), one function per method of the surface.
//!
//! A call that can raise (`update`, the clipboard) returns a status and leaves
//! its message for `error()`; nothing here raises or unwinds into C++.

use std::ffi::{CStr, CString, c_char, c_int};
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

use susanoo_input::scancode::NUM_SCANCODES;
use susanoo_input::{BindingDesc, ButtonCode, ButtonState, Input, InputSnapshot, MouseMapping};
use susanoo_ruby::input::EngineInput;

use crate::devices::{devices_hook, pad_active_hook, reset_hook};
use crate::input::keys_hook;

/// `RbException` numbers the statuses carry (binding-util.h): `1 +` one of them.
const RB_EXC_RUNTIME_ERROR: c_int = 10;
const RB_EXC_SYSTEM_EXIT: c_int = 9;

/// The `MKXPZ_INPUT_*` bits of a button's state.
const PRESSED: u8 = 1;
const TRIGGERED: u8 = 2;
const REPEATED: u8 = 4;
const RELEASED: u8 = 8;

/// The pad's button and axis counts (`Input::PadButtonCount`, `PadAxisCount`).
const PAD_BUTTON_COUNT: usize = 21;
const PAD_AXIS_COUNT: usize = 6;

/// `MkxpzHostInput` (the old host ABI): what the engine's C++ asks of the host's
/// Input. The field order is the header's.
#[repr(C)]
pub struct HostInput {
    create: unsafe extern "C" fn(u32, u32),
    load_bindings: unsafe extern "C" fn(u32, *const c_char),
    recalc_repeat: unsafe extern "C" fn(u32),
    skip_pressed: unsafe extern "C" fn() -> c_int,
    reset_devices: extern "C" fn(),
}

/// The table handed to the engine.
pub const HOST_INPUT: HostInput = HostInput {
    create,
    load_bindings,
    recalc_repeat,
    skip_pressed,
    reset_devices: reset_hook,
};

/// `MkxpzHostInput::loadBindings`: the start-up's key-binding step.
pub(crate) fn load_bindings_now(rgss_version: i32, dir: &std::ffi::CStr) {
    let version = u32::try_from(rgss_version).unwrap_or(0);
    // SAFETY: the entry takes the version and a NUL-terminated directory.
    unsafe { load_bindings(version, dir.as_ptr()) };
}

/// What the Input object is, once the engine has created it.
struct Object {
    /// The state machine: the bindings, the button states and the repeats.
    host: Input,
    /// The frame's raw snapshot: the keys, the pad and the mouse as of the
    /// last update. Boxed, so the pointers the raw-state calls return stay put.
    snap: Box<InputSnapshot>,
    /// The engine's run time at the last update (`Input.delta`).
    last_update: f64,
    /// The last `Input.text_input=` request.
    text_mode: bool,
}

impl Object {
    fn new(rgss_version: u32, fixed_fps: u32) -> Self {
        // The RGSS default frame rate, when the configuration gives none.
        let fps = if fixed_fps > 0 {
            fixed_fps
        } else if rgss_version >= 2 {
            60
        } else {
            40
        };
        let mut host = Input::new(rgss_version, fixed_fps);
        host.recalc_repeat(fps);
        Self {
            host,
            snap: Box::new(InputSnapshot::default()),
            last_update: 0.0,
            text_mode: false,
        }
    }
}

/// The Input object. Created once, on the game thread; every call is made there.
static OBJECT: Mutex<Option<Object>> = Mutex::new(None);

/// The bindings `loadBindings` read on the main thread. The next create or
/// frame takes them, as the C++ message did.
static POSTED: Mutex<Option<Vec<BindingDesc>>> = Mutex::new(None);

/// The RGSS version the engine created the object with (`Input.rgss_version`).
static RGSS_VERSION: AtomicI32 = AtomicI32::new(0);

/// The message of the last call that failed (`error()`).
static ERROR: Mutex<Option<CString>> = Mutex::new(None);

/// Logged once: the engine's keyboard hook gave no state.
static KEYS_LOGGED: AtomicBool = AtomicBool::new(false);

/// A frame with nothing in it, for a call made before the object exists.
static NO_FRAME: InputSnapshot = InputSnapshot {
    keys: [0; NUM_SCANCODES],
    pad_buttons: [0; 24],
    pad_axes: [0; 8],
    mouse_buttons: [0; 32],
    mouse_x: 0,
    mouse_y: 0,
    scroll_v: 0,
    mouse_in_window: 0,
    reserved: [0; 3],
};

fn lock_object() -> MutexGuard<'static, Option<Object>> {
    OBJECT.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Runs `action` on the object, or answers `missing` when there is none.
fn with_object<R>(missing: R, action: impl FnOnce(&mut Object) -> R) -> R {
    match lock_object().as_mut() {
        Some(object) => action(object),
        None => missing,
    }
}

/// The run's clock, in seconds (`SharedState::runTime`): the host's.
fn now() -> f64 {
    crate::shared_host::run_time()
}

/// The engine's run time in seconds, for the modules that need the same clock
/// the bitmap animations step by (`Graphics.delta`, the frame's animations).
pub(crate) fn run_time() -> f64 {
    now()
}

/// `MkxpzHostInput::recalcRepeat`, for `Graphics.update` (it follows the
/// rounded average frame rate).
pub(crate) fn repeat_every(fps: u32) {
    // SAFETY: the table is the host's, installed before the engine starts.
    unsafe { (HOST_INPUT.recalc_repeat)(fps) };
}

/// `MkxpzHostInput::skipPressed`, for `Graphics.play_movie`'s skippable
/// playback (one frame, then `C` or `B` triggered).
pub(crate) fn skipping() -> bool {
    // SAFETY: as above; the call takes a frame and reports a button.
    unsafe { (HOST_INPUT.skip_pressed)() != 0 }
}

fn set_error(message: &str) {
    let text = CString::new(message.replace('\0', "")).unwrap_or_default();
    *ERROR.lock().unwrap_or_else(PoisonError::into_inner) = Some(text);
}

/// The text of a C string, or "" for NULL.
///
/// # Safety
/// `text` is NULL or a NUL-terminated string that lives for the call.
unsafe fn text_of<'a>(text: *const c_char) -> &'a str {
    if text.is_null() {
        return "";
    }
    // SAFETY: forwarded precondition.
    unsafe { CStr::from_ptr(text) }.to_str().unwrap_or("")
}

fn flag(value: bool) -> c_int {
    c_int::from(value)
}

/// One bit of a button's state, as 0 or 1.
fn bit(state: ButtonState, mask: u8) -> c_int {
    flag(state.flags() & mask != 0)
}

// --- The frame ----------------------------------------------------------------

/// Takes the posted bindings, if any (`checkBindingChange`).
fn apply_posted(object: &mut Object) {
    let posted = POSTED.lock().unwrap_or_else(PoisonError::into_inner).take();
    if let Some(descs) = posted {
        object.host.set_bindings(&descs);
    }
}

/// The frame's snapshot: the keyboard from the engine's keys hook, then the pad,
/// the mouse and the scroll from the devices (`captureFrame`).
fn capture(snap: &mut InputSnapshot) {
    *snap = InputSnapshot::default();
    // SAFETY: `keys` is the snapshot's own array, and the hook writes exactly
    // NUM_SCANCODES bytes into it.
    let keys = unsafe {
        keys_hook(
            ptr::null_mut(),
            snap.keys.as_mut_ptr(),
            NUM_SCANCODES as c_int,
        )
    };
    if keys == 0 && !KEYS_LOGGED.swap(true, Ordering::Relaxed) {
        crate::host::log("input: the host gives no keyboard state; no keys are down");
    }
    // SAFETY: `snap` is a live, writable snapshot.
    unsafe { devices_hook(snap) };
}

/// One frame without the shutdown check (`Input::update` after it).
fn take_frame(object: &mut Object) {
    apply_posted(object);
    let now = now();
    capture(&mut object.snap);
    object.host.update(&object.snap, now);
    object.last_update = now;
}

/// The mouse mapping: the picture's placement in the window and the two
/// picture knobs of the configuration, as the engine's `mouseMapping` answered.
fn mouse_mapping() -> MouseMapping {
    let (ratio_x, ratio_y, offset_x, offset_y) = crate::graphics_engine::screen_mapping();
    MouseMapping {
        offset: (offset_x, offset_y),
        ratio: (ratio_x as f32, ratio_y as f32),
        hires: crate::graphics_engine::hires_setting(),
        framebuffer_scale: crate::graphics_engine::framebuffer_scaling_setting(),
    }
}

/// The engine's shutdown check. Returns the message when the host has ended the
/// script (the status is then `SystemExit`): `SharedState::checkShutdown` is
/// this crate's now (`ruby_host.rs`), so the check is a call, not a table entry
/// and a caught C++ `longjmp`.
fn shutdown_requested() -> Option<String> {
    crate::ruby_host::check_shutdown()
}

// --- HostInput: the engine's C++ calls -----------------------------------------

/// `MkxpzHostInput::create`: the object, with the bindings read so far.
/// `create` for the run the host starts (`shared_host::start`): the same
/// entry the table carries.
pub(crate) fn create_run(rgss_version: i32, fixed_fps: i32) {
    let version = u32::try_from(rgss_version).unwrap_or(0);
    let fps = u32::try_from(fixed_fps).unwrap_or(0);
    // SAFETY: the entry point takes two numbers.
    unsafe { create(version, fps) };
}

unsafe extern "C" fn create(rgss_version: u32, fixed_fps: u32) {
    let _ = std::panic::catch_unwind(|| {
        let mut object = Object::new(rgss_version, fixed_fps);
        apply_posted(&mut object);
        RGSS_VERSION.store(rgss_version as i32, Ordering::Relaxed);
        *lock_object() = Some(object);
    });
}

/// `MkxpzHostInput::loadBindings`: the key bindings of `dir`, for the next frame.
unsafe extern "C" fn load_bindings(rgss_version: u32, dir: *const c_char) {
    let _ = std::panic::catch_unwind(|| {
        // SAFETY: the caller passes its configuration's directory, NUL-terminated.
        let dir = unsafe { text_of(dir) };
        let descs = susanoo_input::file::load_bindings(dir, rgss_version);
        *POSTED.lock().unwrap_or_else(PoisonError::into_inner) = Some(descs);
    });
}

/// `MkxpzHostInput::recalcRepeat`: a zero frame rate is ignored.
unsafe extern "C" fn recalc_repeat(fps: u32) {
    if fps == 0 {
        return;
    }
    let _ = std::panic::catch_unwind(|| {
        with_object((), |object| object.host.recalc_repeat(fps));
    });
}

/// `MkxpzHostInput::skipPressed`: one frame, then whether C or B is triggered.
unsafe extern "C" fn skip_pressed() -> c_int {
    std::panic::catch_unwind(|| {
        with_object(0, |object| {
            take_frame(object);
            flag(
                object.host.is_triggered(ButtonCode::C.0)
                    || object.host.is_triggered(ButtonCode::B.0),
            )
        })
    })
    .unwrap_or(0)
}

// --- RUBY_TABLE: the Ruby module's calls ------------------------------------------

/// `Input.update`: the shutdown check, then the frame.
unsafe extern "C" fn update() -> c_int {
    if let Some(message) = shutdown_requested() {
        set_error(&message);
        return 1 + RB_EXC_SYSTEM_EXIT;
    }
    with_object((), take_frame);
    0
}

/// `Input.delta`: the run time since the last update.
unsafe extern "C" fn delta() -> f64 {
    let now = now();
    with_object(0.0, |object| now - object.last_update)
}

unsafe extern "C" fn button_pressed(button: c_int) -> c_int {
    with_object(0, |o| flag(o.host.is_pressed(button)))
}

unsafe extern "C" fn button_triggered(button: c_int) -> c_int {
    with_object(0, |o| flag(o.host.is_triggered(button)))
}

unsafe extern "C" fn button_repeated(button: c_int) -> c_int {
    with_object(0, |o| flag(o.host.is_repeated(button)))
}

unsafe extern "C" fn button_released(button: c_int) -> c_int {
    with_object(0, |o| flag(o.host.is_released(button)))
}

unsafe extern "C" fn button_count(button: c_int) -> u32 {
    with_object(0, |o| o.host.count(button))
}

unsafe extern "C" fn button_repeat_time(button: c_int) -> f64 {
    let now = now();
    with_object(0.0, |o| o.host.repeat_time(button, now))
}

unsafe extern "C" fn key_pressed(code: c_int, is_vkey: c_int) -> c_int {
    with_object(0, |o| bit(o.host.key_state(code, is_vkey != 0), PRESSED))
}

unsafe extern "C" fn key_triggered(code: c_int, is_vkey: c_int) -> c_int {
    with_object(0, |o| bit(o.host.key_state(code, is_vkey != 0), TRIGGERED))
}

unsafe extern "C" fn key_repeated(code: c_int, is_vkey: c_int) -> c_int {
    with_object(0, |o| bit(o.host.key_state(code, is_vkey != 0), REPEATED))
}

unsafe extern "C" fn key_released(code: c_int, is_vkey: c_int) -> c_int {
    with_object(0, |o| bit(o.host.key_state(code, is_vkey != 0), RELEASED))
}

unsafe extern "C" fn key_count(code: c_int, is_vkey: c_int) -> u32 {
    with_object(0, |o| o.host.key_repeat_count(code, is_vkey != 0))
}

unsafe extern "C" fn key_repeat_time(code: c_int, is_vkey: c_int) -> f64 {
    let now = now();
    with_object(0.0, |o| o.host.key_repeat_time(code, is_vkey != 0, now))
}

/// The scancode of a key name (`strToScancode`); 0 for an unknown name.
unsafe extern "C" fn scancode_of(name: *const c_char) -> c_int {
    // SAFETY: the Ruby side passes a NUL-terminated name for the call.
    let name = unsafe { text_of(name) };
    c_int::from(susanoo_input::scancode::from_name(name))
}

/// The pad button of a controller button name (`strToGCButton`); 0 if unknown.
unsafe extern "C" fn controller_button_of(name: *const c_char) -> c_int {
    // SAFETY: as `scancode_of`.
    let name = unsafe { text_of(name) };
    c_int::from(susanoo_input::codes::pad::button_from_name(name))
}

unsafe extern "C" fn dir4() -> c_int {
    with_object(0, |o| o.host.dir4_value())
}

unsafe extern "C" fn dir8() -> c_int {
    with_object(0, |o| o.host.dir8_value())
}

unsafe extern "C" fn mouse_x() -> c_int {
    let mapping = mouse_mapping();
    with_object(0, |o| o.host.mouse_x(&mapping))
}

unsafe extern "C" fn mouse_y() -> c_int {
    let mapping = mouse_mapping();
    with_object(0, |o| o.host.mouse_y(&mapping))
}

unsafe extern "C" fn scroll_v() -> c_int {
    with_object(0, |o| o.snap.scroll_v)
}

unsafe extern "C" fn mouse_in_window() -> c_int {
    with_object(0, |o| flag(o.snap.mouse_in_window != 0))
}

/// The frame's raw states. The pointers stay valid until the next update: the
/// snapshot is boxed, and the object is only replaced by a create.
unsafe extern "C" fn raw_key_states(length: *mut usize) -> *const u8 {
    let guard = lock_object();
    let snap: &InputSnapshot = guard.as_ref().map_or(&NO_FRAME, |o| o.snap.as_ref());
    // SAFETY: `length` is the caller's out-parameter.
    unsafe { *length = NUM_SCANCODES };
    snap.keys.as_ptr()
}

unsafe extern "C" fn raw_button_states(length: *mut usize) -> *const u8 {
    let guard = lock_object();
    let snap: &InputSnapshot = guard.as_ref().map_or(&NO_FRAME, |o| o.snap.as_ref());
    // SAFETY: as `raw_key_states`.
    unsafe { *length = PAD_BUTTON_COUNT };
    snap.pad_buttons.as_ptr()
}

unsafe extern "C" fn raw_axes(length: *mut usize) -> *const i16 {
    let guard = lock_object();
    let snap: &InputSnapshot = guard.as_ref().map_or(&NO_FRAME, |o| o.snap.as_ref());
    // SAFETY: as `raw_key_states`.
    unsafe { *length = PAD_AXIS_COUNT };
    snap.pad_axes.as_ptr()
}

unsafe extern "C" fn controller_connected() -> c_int {
    flag(pad_active_hook() != 0)
}

/// The host gives no controller name yet.
unsafe extern "C" fn controller_name() -> *const c_char {
    c"".as_ptr()
}

/// The host gives no power level yet: unknown.
unsafe extern "C" fn controller_power_level() -> c_int {
    -1
}

/// One raw axis (the snapshot's value); 0 when the index is out of range.
unsafe extern "C" fn controller_axis(axis: c_int) -> i16 {
    with_object(0, |o| match usize::try_from(axis) {
        Ok(index) if index < PAD_AXIS_COUNT => o.snap.pad_axes[index],
        _ => 0,
    })
}

unsafe extern "C" fn controller_pressed_ex(button: c_int) -> c_int {
    with_object(0, |o| bit(o.host.pad_state(button), PRESSED))
}

unsafe extern "C" fn controller_triggered_ex(button: c_int) -> c_int {
    with_object(0, |o| bit(o.host.pad_state(button), TRIGGERED))
}

unsafe extern "C" fn controller_repeated_ex(button: c_int) -> c_int {
    with_object(0, |o| bit(o.host.pad_state(button), REPEATED))
}

unsafe extern "C" fn controller_released_ex(button: c_int) -> c_int {
    with_object(0, |o| bit(o.host.pad_state(button), RELEASED))
}

unsafe extern "C" fn controller_repeat_count(button: c_int) -> u32 {
    with_object(0, |o| o.host.pad_repeat_count(button))
}

unsafe extern "C" fn controller_repeat_time(button: c_int) -> f64 {
    let now = now();
    with_object(0.0, |o| o.host.pad_repeat_time(button, now))
}

unsafe extern "C" fn text_input_mode() -> c_int {
    with_object(0, |o| flag(o.text_mode))
}

/// `Input.text_input=`: the object's flag, and the event thread's request.
unsafe extern "C" fn set_text_input_mode(mode: c_int) -> c_int {
    let on = mode != 0;
    with_object((), |o| o.text_mode = on);
    if let Some((_sync, event)) = crate::engine::current_run() {
        crate::event_loop::send_request(
            event,
            crate::event_loop::request::TEXT_MODE,
            c_int::from(on),
            0,
        );
    }
    0
}

/// `Input.gets`: the engine's text, taken and cleared under its lock.
unsafe extern "C" fn take_text() -> *const c_char {
    let state = crate::engine::current_run().map_or(ptr::null_mut(), |(_sync, event)| event);
    crate::event_loop::take_text_now(state)
}

/// `Input.clipboard`: the host has none, so the call fails.
unsafe extern "C" fn clipboard_get() -> c_int {
    set_error("Input.clipboard is not supported by the Susanoo host yet");
    1 + RB_EXC_RUNTIME_ERROR
}

/// `Input.clipboard=`: the host has none, so the call fails.
unsafe extern "C" fn clipboard_set(_text: *const c_char) -> c_int {
    set_error("Input.clipboard= is not supported by the Susanoo host yet");
    1 + RB_EXC_RUNTIME_ERROR
}

/// The message of the last failed call, valid until the next call.
unsafe extern "C" fn error() -> *const c_char {
    match ERROR
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()
    {
        Some(message) => message.as_ptr(),
        None => c"".as_ptr(),
    }
}

/// `SharedState::rgssVersion`: 1, 2 or 3.
unsafe extern "C" fn rgss_version() -> c_int {
    RGSS_VERSION.load(Ordering::Relaxed)
}

/// The table the Ruby `Input` module is defined over (`susanoo_ruby::input`).
pub static RUBY_TABLE: EngineInput = EngineInput {
    update,
    delta,
    button_pressed,
    button_triggered,
    button_repeated,
    button_released,
    button_count,
    button_repeat_time,
    key_pressed,
    key_triggered,
    key_repeated,
    key_released,
    key_count,
    key_repeat_time,
    scancode_of,
    controller_button_of,
    dir4,
    dir8,
    mouse_x,
    mouse_y,
    scroll_v,
    mouse_in_window,
    raw_key_states,
    raw_button_states,
    raw_axes,
    controller_connected,
    controller_name,
    controller_power_level,
    controller_axis,
    controller_pressed_ex,
    controller_triggered_ex,
    controller_repeated_ex,
    controller_released_ex,
    controller_repeat_count,
    controller_repeat_time,
    text_input_mode,
    set_text_input_mode,
    take_text,
    clipboard_get,
    clipboard_set,
    error,
    rgss_version,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tables_have_the_headers_layout() {
        let word = std::mem::size_of::<usize>();
        // One pointer per field of MkxpzHostInput.
        assert_eq!(std::mem::size_of::<HostInput>(), 5 * word);
    }

    #[test]
    fn a_press_triggers_then_holds() {
        // Left Shift (scancode 225) is Shift (21) in the static bindings.
        let mut object = Object::new(1, 40);
        object.snap.keys[225] = 1;
        let snap = *object.snap.as_ref();
        object.host.update(&snap, 0.0);
        assert!(object.host.is_triggered(21), "pressed and triggered");
        object.host.update(&snap, 0.025);
        assert!(!object.host.is_triggered(21));
        assert!(object.host.is_pressed(21), "held: pressed only");
    }

    #[test]
    fn the_names_are_the_engines() {
        assert_eq!(susanoo_input::scancode::from_name("A"), 4);
        assert_eq!(susanoo_input::scancode::from_name("KP_ENTER"), 88);
        assert_eq!(susanoo_input::scancode::from_name("NOPE"), 0);
        assert_eq!(
            susanoo_input::codes::pad::button_from_name("DPAD_RIGHT"),
            14
        );
        assert_eq!(susanoo_input::codes::pad::button_from_name("NOPE"), 0);
    }
}
