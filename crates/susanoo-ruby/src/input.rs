//! The `Input` module: the functions of `runtime/mkxp-z/binding/input-binding.cpp`,
//! written in Rust.
//!
//! The state is the host's: presses, triggers, repeats, releases, counts, repeat
//! times and the 4- and 8-way directions come from the host's Input through the
//! host's Input object (`susanoo-app`'s `rgss_input.rs`), which hands this
//! module its table. The raw frame, the controller, the text buffer and the
//! mouse mapping are in that object too.
//!
//! Behaviour kept from the C++ (the quirks are deliberate):
//! - button arguments (`getButtonArg`): a Fixnum is the button; a Symbol is
//!   looked up in the `buttoncodes` hash from RGSS3 on, 0 when unknown or before
//!   RGSS3; anything else (a Float, a Bignum, a String) is 0.
//! - the `…ex?` methods take a Symbol as a key name (an unknown name is 0, as the
//!   C++ map gives), otherwise `NUM2INT`, with the virtual-key flag set.
//! - `Controller.*ex?` take a Symbol as a pad button name, otherwise `NUM2INT`.
//! - `Controller.repeatcount` answers `true`/`false` (the C++ wraps a bool), while
//!   `repeatcount` answers an Integer.
//! - `Controller.axes_*` answers the axis values over 32767.0 as Floats, and with
//!   no controller it has two extra leading zeros (four entries).
//! - `text_input=` returns the C `bool` as a `VALUE`: `true` is the Integer 0 (the
//!   value 1), `false` is `false`.
//! - `clipboard` and `clipboard=` raise the engine's RuntimeError (the host has
//!   no clipboard); `clipboard=` converts its argument with `SafeStringValue`.

use std::ffi::{CStr, CString, c_char, c_int};
use std::sync::OnceLock;

use magnus::rb_sys::{AsRawValue, FromRawValue};
use magnus::{Error, RArray, RHash, RString, Ruby, Symbol, Value, method, prelude::*};

use crate::binding::{self, protect_raw};
use crate::status;

/// The Input object's calls (`susanoo-app`'s `rgss_input::RUBY_TABLE`). Each
/// returns a status, or a value; the field order is fixed by this layout test.
#[repr(C)]
pub struct EngineInput {
    pub update: unsafe extern "C" fn() -> c_int,
    pub delta: unsafe extern "C" fn() -> f64,
    pub button_pressed: unsafe extern "C" fn(c_int) -> c_int,
    pub button_triggered: unsafe extern "C" fn(c_int) -> c_int,
    pub button_repeated: unsafe extern "C" fn(c_int) -> c_int,
    pub button_released: unsafe extern "C" fn(c_int) -> c_int,
    pub button_count: unsafe extern "C" fn(c_int) -> u32,
    pub button_repeat_time: unsafe extern "C" fn(c_int) -> f64,
    pub key_pressed: unsafe extern "C" fn(c_int, c_int) -> c_int,
    pub key_triggered: unsafe extern "C" fn(c_int, c_int) -> c_int,
    pub key_repeated: unsafe extern "C" fn(c_int, c_int) -> c_int,
    pub key_released: unsafe extern "C" fn(c_int, c_int) -> c_int,
    pub key_count: unsafe extern "C" fn(c_int, c_int) -> u32,
    pub key_repeat_time: unsafe extern "C" fn(c_int, c_int) -> f64,
    pub scancode_of: unsafe extern "C" fn(*const c_char) -> c_int,
    pub controller_button_of: unsafe extern "C" fn(*const c_char) -> c_int,
    pub dir4: unsafe extern "C" fn() -> c_int,
    pub dir8: unsafe extern "C" fn() -> c_int,
    pub mouse_x: unsafe extern "C" fn() -> c_int,
    pub mouse_y: unsafe extern "C" fn() -> c_int,
    pub scroll_v: unsafe extern "C" fn() -> c_int,
    pub mouse_in_window: unsafe extern "C" fn() -> c_int,
    pub raw_key_states: unsafe extern "C" fn(*mut usize) -> *const u8,
    pub raw_button_states: unsafe extern "C" fn(*mut usize) -> *const u8,
    pub raw_axes: unsafe extern "C" fn(*mut usize) -> *const i16,
    pub controller_connected: unsafe extern "C" fn() -> c_int,
    pub controller_name: unsafe extern "C" fn() -> *const c_char,
    pub controller_power_level: unsafe extern "C" fn() -> c_int,
    pub controller_axis: unsafe extern "C" fn(c_int) -> i16,
    pub controller_pressed_ex: unsafe extern "C" fn(c_int) -> c_int,
    pub controller_triggered_ex: unsafe extern "C" fn(c_int) -> c_int,
    pub controller_repeated_ex: unsafe extern "C" fn(c_int) -> c_int,
    pub controller_released_ex: unsafe extern "C" fn(c_int) -> c_int,
    pub controller_repeat_count: unsafe extern "C" fn(c_int) -> u32,
    pub controller_repeat_time: unsafe extern "C" fn(c_int) -> f64,
    pub text_input_mode: unsafe extern "C" fn() -> c_int,
    pub set_text_input_mode: unsafe extern "C" fn(c_int) -> c_int,
    pub take_text: unsafe extern "C" fn() -> *const c_char,
    pub clipboard_get: unsafe extern "C" fn() -> c_int,
    pub clipboard_set: unsafe extern "C" fn(*const c_char) -> c_int,
    pub error: unsafe extern "C" fn() -> *const c_char,
    pub rgss_version: unsafe extern "C" fn() -> c_int,
}

static ENGINE: OnceLock<&'static EngineInput> = OnceLock::new();

/// Hands the engine's Input table to the Rust module.
pub fn install(table: &'static EngineInput) {
    let _ = ENGINE.set(table);
}

fn engine() -> &'static EngineInput {
    ENGINE
        .get()
        .copied()
        .expect("susanoo-ruby: the engine's Input table is not installed")
}

/// The button codes of `buttonCodes` (input-binding.cpp), in the C++ order, with
/// the numbers of `Input::ButtonCode` (input.h). The surface exposes exactly
/// these constants.
pub const BUTTON_CODES: &[(&str, c_int)] = &[
    ("DOWN", 2),
    ("LEFT", 4),
    ("RIGHT", 6),
    ("UP", 8),
    ("C", 13),
    ("Z", 16),
    ("A", 11),
    ("B", 12),
    ("X", 14),
    ("Y", 15),
    ("L", 17),
    ("R", 18),
    ("SHIFT", 21),
    ("CTRL", 22),
    ("ALT", 23),
    ("F5", 25),
    ("F6", 26),
    ("F7", 27),
    ("F8", 28),
    ("F9", 29),
    ("MOUSELEFT", 38),
    ("MOUSEMIDDLE", 39),
    ("MOUSERIGHT", 40),
    ("MOUSEX1", 41),
    ("MOUSEX2", 42),
];

/// `Input::None`: what an unknown button name or a non-button value is.
pub const NONE: c_int = 0;

/// The scale of the controller's axes (`/ 32767.0`).
const AXIS_SCALE: f64 = 32767.0;

/// The name of the hidden instance variable that holds the button hash
/// (`rb_iv_set(module, "buttoncodes", ...)`).
const BUTTON_HASH: &[u8] = b"buttoncodes\0";

/// `FIXNUM_P`: a value tagged as a Fixnum (the low bit set).
fn is_fixnum(value: Value) -> bool {
    value.as_raw() & 1 == 1
}

fn is_symbol(ruby: &Ruby, value: Value) -> bool {
    value.is_kind_of(ruby.class_symbol())
}

/// The name of a Symbol, for the key and pad name tables. An unnamed symbol is
/// the empty name, which no table has.
fn symbol_name(value: Value) -> CString {
    let name = Symbol::from_value(value)
        .and_then(|symbol| symbol.name().ok().map(|name| name.into_owned()))
        .unwrap_or_default();
    CString::new(name).unwrap_or_default()
}

/// `getButtonArg`: a Fixnum is the button (`FIX2INT`); a Symbol is looked up in
/// the hash from RGSS3 on; anything else is 0.
fn button_of(ruby: &Ruby, value: Value) -> Result<c_int, Error> {
    if is_fixnum(value) {
        return binding::num2int(value);
    }
    let rgss = unsafe { (engine().rgss_version)() };
    if is_symbol(ruby, value) && rgss >= 3 {
        return Ok(button_hash_lookup(ruby, value)?.unwrap_or(NONE));
    }
    Ok(NONE)
}

/// `rb_hash_lookup2(buttoncodeHash, sym, Input::None)` on the hash the module
/// keeps. `None` when the key is missing.
fn button_hash_lookup(ruby: &Ruby, symbol: Value) -> Result<Option<c_int>, Error> {
    let module = ruby.define_module("Input")?;
    let raw = unsafe { rb_sys::rb_iv_get(module.as_raw(), BUTTON_HASH.as_ptr() as *const c_char) };
    let Some(hash) = RHash::from_value(unsafe { Value::from_raw(raw) }) else {
        return Ok(None);
    };
    let found: Value = hash.lookup2(symbol, ruby.integer_from_i64(NONE as i64))?;
    binding::num2int(found).map(Some)
}

/// The one argument of a method that takes exactly one (`rb_check_argc`, then
/// `rb_scan_args("1")`): the same ArgumentError either way.
fn one(ruby: &Ruby, argv: &[Value]) -> Result<Value, Error> {
    binding::arity(argv.len(), 1).map_err(|error| binding::arg_error(ruby, error))?;
    Ok(argv[0])
}

/// A UTF-8 Ruby String from C bytes (`rb_utf8_str_new`). Never raises here.
fn utf8(ruby: &Ruby, bytes: &[u8]) -> Value {
    let _ = ruby;
    let raw = unsafe { rb_sys::rb_utf8_str_new(bytes.as_ptr() as *const c_char, bytes.len() as _) };
    unsafe { Value::from_raw(raw) }
}

/// The bytes of a C string the engine returned (up to its NUL); empty for NULL.
fn c_bytes<'a>(raw: *const c_char) -> &'a [u8] {
    if raw.is_null() {
        &[]
    } else {
        unsafe { CStr::from_ptr(raw) }.to_bytes()
    }
}

/// An Array of true/false, one per byte of `states` (`rb_bool_new` per entry).
fn bools(ruby: &Ruby, states: *const u8, length: usize) -> Result<RArray, Error> {
    let array = ruby.ary_new_capa(length);
    for i in 0..length {
        let set = unsafe { *states.add(i) } != 0;
        array.push(set)?;
    }
    Ok(array)
}

// --- Button queries -----------------------------------------------------------

/// `press?`, `trigger?`, `repeat?`, `release?`: one button, a true/false.
macro_rules! button_query {
    ($name:ident, $field:ident) => {
        fn $name(ruby: &Ruby, _this: Value, argv: &[Value]) -> Result<bool, Error> {
            let button = button_of(ruby, one(ruby, argv)?)?;
            Ok(unsafe { (engine().$field)(button) } != 0)
        }
    };
}

button_query!(press, button_pressed);
button_query!(trigger, button_triggered);
button_query!(repeat, button_repeated);
button_query!(release, button_released);

/// `count(button)`: the frame count, as an Integer.
fn count(ruby: &Ruby, _this: Value, argv: &[Value]) -> Result<Value, Error> {
    let button = button_of(ruby, one(ruby, argv)?)?;
    let n = unsafe { (engine().button_count)(button) };
    Ok(ruby.integer_from_i64(n as i64).as_value())
}

/// `time?(button)`: the repeat time, as a Float.
fn time(ruby: &Ruby, _this: Value, argv: &[Value]) -> Result<Value, Error> {
    let button = button_of(ruby, one(ruby, argv)?)?;
    Ok(ruby
        .float_from_f64(unsafe { (engine().button_repeat_time)(button) })
        .as_value())
}

// --- The Ex forms: a key by name or by number ---------------------------------

/// The key of an Ex argument: a Symbol is a key name (scancode, not a virtual
/// key); anything else is `NUM2INT` as a virtual key. Returns (code, is_vkey).
fn key_of(ruby: &Ruby, value: Value) -> Result<(c_int, c_int), Error> {
    if is_symbol(ruby, value) {
        let name = symbol_name(value);
        return Ok((unsafe { (engine().scancode_of)(name.as_ptr()) }, 0));
    }
    Ok((binding::num2int(value)?, 1))
}

macro_rules! key_query {
    ($name:ident, $field:ident) => {
        fn $name(ruby: &Ruby, _this: Value, argv: &[Value]) -> Result<bool, Error> {
            let (code, vkey) = key_of(ruby, one(ruby, argv)?)?;
            Ok(unsafe { (engine().$field)(code, vkey) } != 0)
        }
    };
}

key_query!(press_ex, key_pressed);
key_query!(trigger_ex, key_triggered);
key_query!(repeat_ex, key_repeated);
key_query!(release_ex, key_released);

/// `repeatcount(key)`: the Ex count, as an Integer.
fn repeat_count_ex(ruby: &Ruby, _this: Value, argv: &[Value]) -> Result<Value, Error> {
    let (code, vkey) = key_of(ruby, one(ruby, argv)?)?;
    let n = unsafe { (engine().key_count)(code, vkey) };
    Ok(ruby.integer_from_i64(n as i64).as_value())
}

/// `timeex?(key)`: the Ex repeat time, as a Float.
fn time_ex(ruby: &Ruby, _this: Value, argv: &[Value]) -> Result<Value, Error> {
    let (code, vkey) = key_of(ruby, one(ruby, argv)?)?;
    Ok(ruby
        .float_from_f64(unsafe { (engine().key_repeat_time)(code, vkey) })
        .as_value())
}

// --- Directions, time and the frame -------------------------------------------

/// `dir4`: the 4-way direction, as an Integer (0 for none).
fn dir4(ruby: &Ruby, _this: Value, _argv: &[Value]) -> Result<Value, Error> {
    Ok(ruby
        .integer_from_i64(unsafe { (engine().dir4)() } as i64)
        .as_value())
}

/// `dir8`: the 8-way direction, as an Integer.
fn dir8(ruby: &Ruby, _this: Value, _argv: &[Value]) -> Result<Value, Error> {
    Ok(ruby
        .integer_from_i64(unsafe { (engine().dir8)() } as i64)
        .as_value())
}

/// `delta`: the run time since the last update, as a Float.
fn delta(ruby: &Ruby, _this: Value, _argv: &[Value]) -> Result<Value, Error> {
    Ok(ruby
        .float_from_f64(unsafe { (engine().delta)() })
        .as_value())
}

/// `update`: takes the frame. The engine may raise its shutdown exception here,
/// which the status carries.
fn update(ruby: &Ruby, _this: Value, _argv: &[Value]) -> Result<Value, Error> {
    status::check(ruby, unsafe { (engine().update)() }, engine().error)?;
    Ok(ruby.qnil().as_value())
}

// --- Mouse, scroll and raw states ---------------------------------------------

fn mouse_x(ruby: &Ruby, _this: Value, _argv: &[Value]) -> Result<Value, Error> {
    Ok(ruby
        .integer_from_i64(unsafe { (engine().mouse_x)() } as i64)
        .as_value())
}

fn mouse_y(ruby: &Ruby, _this: Value, _argv: &[Value]) -> Result<Value, Error> {
    Ok(ruby
        .integer_from_i64(unsafe { (engine().mouse_y)() } as i64)
        .as_value())
}

fn scroll_v(ruby: &Ruby, _this: Value, _argv: &[Value]) -> Result<Value, Error> {
    Ok(ruby
        .integer_from_i64(unsafe { (engine().scroll_v)() } as i64)
        .as_value())
}

fn mouse_in_window(_ruby: &Ruby, _this: Value, _argv: &[Value]) -> Result<bool, Error> {
    Ok(unsafe { (engine().mouse_in_window)() } != 0)
}

/// `raw_key_states`: an Array of true/false, one per key.
fn raw_key_states(ruby: &Ruby, _this: Value, _argv: &[Value]) -> Result<RArray, Error> {
    let mut length = 0usize;
    let states = unsafe { (engine().raw_key_states)(&mut length) };
    bools(ruby, states, length)
}

// --- The controller -----------------------------------------------------------

fn controller_connected(_ruby: &Ruby, _this: Value, _argv: &[Value]) -> Result<bool, Error> {
    Ok(unsafe { (engine().controller_connected)() } != 0)
}

/// `Controller.name`: the name, or "" when no controller is connected.
fn controller_name(ruby: &Ruby, _this: Value, _argv: &[Value]) -> Result<Value, Error> {
    let connected = unsafe { (engine().controller_connected)() } != 0;
    let bytes = if connected {
        c_bytes(unsafe { (engine().controller_name)() })
    } else {
        &[]
    };
    Ok(utf8(ruby, bytes))
}

/// `Controller.power_level`: a Symbol. With no controller it is `:UNKNOWN`;
/// otherwise the level's name, and any level the engine does not name is
/// `:UNKNOWN` too (the host gives none yet, so the engine answers unknown).
fn controller_power_level(ruby: &Ruby, _this: Value, _argv: &[Value]) -> Result<Value, Error> {
    let connected = unsafe { (engine().controller_connected)() } != 0;
    let level = if connected {
        unsafe { (engine().controller_power_level)() }
    } else {
        -1
    };
    let name = match level {
        5 => "MAX",
        4 => "WIRED",
        3 => "FULL",
        2 => "MEDIUM",
        1 => "LOW",
        0 => "EMPTY",
        _ => "UNKNOWN",
    };
    Ok(ruby.to_symbol(name).as_value())
}

/// `axes_left`, `axes_right`, `axes_trigger`: `[x, y]` as Floats over 32767.0.
/// The C++ pushes two zeros first when no controller is connected, so that
/// Array has four entries; kept as it is.
fn axes(ruby: &Ruby, first: c_int, second: c_int) -> Result<RArray, Error> {
    let array = ruby.ary_new();
    if unsafe { (engine().controller_connected)() } == 0 {
        array.push(ruby.float_from_f64(0.0))?;
        array.push(ruby.float_from_f64(0.0))?;
    }
    let x = unsafe { (engine().controller_axis)(first) } as f64;
    let y = unsafe { (engine().controller_axis)(second) } as f64;
    array.push(ruby.float_from_f64(x / AXIS_SCALE))?;
    array.push(ruby.float_from_f64(y / AXIS_SCALE))?;
    Ok(array)
}

fn axes_left(ruby: &Ruby, _this: Value, _argv: &[Value]) -> Result<RArray, Error> {
    axes(ruby, 0, 1)
}

fn axes_right(ruby: &Ruby, _this: Value, _argv: &[Value]) -> Result<RArray, Error> {
    axes(ruby, 2, 3)
}

fn axes_trigger(ruby: &Ruby, _this: Value, _argv: &[Value]) -> Result<RArray, Error> {
    axes(ruby, 4, 5)
}

/// The pad button of an Ex argument: a Symbol is a button name; anything else is
/// `NUM2INT`.
fn pad_of(ruby: &Ruby, value: Value) -> Result<c_int, Error> {
    if is_symbol(ruby, value) {
        let name = symbol_name(value);
        return Ok(unsafe { (engine().controller_button_of)(name.as_ptr()) });
    }
    binding::num2int(value)
}

/// `Controller.pressex?` and the other three state queries.
macro_rules! pad_query {
    ($name:ident, $field:ident) => {
        fn $name(ruby: &Ruby, _this: Value, argv: &[Value]) -> Result<bool, Error> {
            let button = pad_of(ruby, one(ruby, argv)?)?;
            Ok(unsafe { (engine().$field)(button) } != 0)
        }
    };
}

pad_query!(pad_press_ex, controller_pressed_ex);
pad_query!(pad_trigger_ex, controller_triggered_ex);
pad_query!(pad_repeat_ex, controller_repeated_ex);
pad_query!(pad_release_ex, controller_released_ex);

/// `Controller.repeatcount(button)`: true or false (the C++ wraps the count in a
/// bool, `rb_bool_new`).
fn pad_repeat_count(ruby: &Ruby, _this: Value, argv: &[Value]) -> Result<bool, Error> {
    let button = pad_of(ruby, one(ruby, argv)?)?;
    Ok(unsafe { (engine().controller_repeat_count)(button) } != 0)
}

/// `Controller.timeex?(button)`: the repeat time, as a Float.
fn pad_time_ex(ruby: &Ruby, _this: Value, argv: &[Value]) -> Result<Value, Error> {
    let button = pad_of(ruby, one(ruby, argv)?)?;
    Ok(ruby
        .float_from_f64(unsafe { (engine().controller_repeat_time)(button) })
        .as_value())
}

/// `Controller.raw_button_states`: an Array of true/false, one per pad button.
fn raw_button_states(ruby: &Ruby, _this: Value, _argv: &[Value]) -> Result<RArray, Error> {
    let mut length = 0usize;
    let states = unsafe { (engine().raw_button_states)(&mut length) };
    bools(ruby, states, length)
}

/// `Controller.raw_axes`: an Array of Floats, one per axis, over 32767.0.
fn raw_axes(ruby: &Ruby, _this: Value, _argv: &[Value]) -> Result<RArray, Error> {
    let mut length = 0usize;
    let axes = unsafe { (engine().raw_axes)(&mut length) };
    let array = ruby.ary_new_capa(length);
    for i in 0..length {
        let value = unsafe { *axes.add(i) } as f64;
        array.push(ruby.float_from_f64(value / AXIS_SCALE))?;
    }
    Ok(array)
}

// --- Text, clipboard and the mode ---------------------------------------------

/// `text_input`: the mode, as true/false.
fn text_input_get(_ruby: &Ruby, _this: Value, _argv: &[Value]) -> Result<bool, Error> {
    Ok(unsafe { (engine().text_input_mode)() } != 0)
}

/// `text_input=(mode)`: sets the mode. The C++ returns its `bool` as a `VALUE`,
/// so `true` reads back as the Integer 0 (the VALUE 1) and `false` as `false`.
fn text_input_set(ruby: &Ruby, _this: Value, argv: &[Value]) -> Result<Value, Error> {
    let args = binding::scan(ruby, argv, "b")?;
    let mode = binding::argument_bool(&args, 0);
    unsafe { (engine().set_text_input_mode)(mode as c_int) };
    Ok(if mode {
        ruby.integer_from_i64(0).as_value()
    } else {
        ruby.qfalse().as_value()
    })
}

/// `gets`: the text typed since the last call, as a UTF-8 String, then cleared.
fn gets(ruby: &Ruby, _this: Value, _argv: &[Value]) -> Result<Value, Error> {
    let bytes = c_bytes(unsafe { (engine().take_text)() });
    Ok(utf8(ruby, bytes))
}

/// `clipboard`: the host has none; the engine's RuntimeError is raised.
fn clipboard_get(ruby: &Ruby, _this: Value, _argv: &[Value]) -> Result<Value, Error> {
    status::check(ruby, unsafe { (engine().clipboard_get)() }, engine().error)?;
    Ok(ruby.qnil().as_value())
}

/// `clipboard=(text)`: one argument, converted with `SafeStringValue` (an
/// implicit conversion, so a TypeError names the class). The host has no
/// clipboard, so the engine's RuntimeError is raised after the conversion.
fn clipboard_set(ruby: &Ruby, _this: Value, argv: &[Value]) -> Result<Value, Error> {
    let value = one(ruby, argv)?;
    let mut raw = value.as_raw();
    // SAFETY: `raw` is the argument; rb_string_value converts it in place.
    let string = protect_raw(|| unsafe { rb_sys::rb_string_value(&mut raw) })?;
    let text = RString::from_value(string)
        .map(|s| unsafe { s.as_slice() }.to_vec())
        .unwrap_or_default();
    let end = text
        .iter()
        .position(|byte| *byte == 0)
        .unwrap_or(text.len());
    let cstring = CString::new(&text[..end]).unwrap_or_default();
    status::check(
        ruby,
        unsafe { (engine().clipboard_set)(cstring.as_ptr()) },
        engine().error,
    )?;
    Ok(value)
}

// --- The module ---------------------------------------------------------------

/// Defines `Input`, its `Controller` submodule and its button constants. In
/// RGSS3 each constant is the Symbol of its name and the module keeps the
/// name-to-code hash the symbol arguments use; before RGSS3 each is an Integer.
pub fn define(ruby: &Ruby) -> Result<(), Error> {
    let module = ruby.define_module("Input")?;

    module.define_module_function("delta", method!(delta, -1))?;
    module.define_module_function("update", method!(update, -1))?;
    module.define_module_function("press?", method!(press, -1))?;
    module.define_module_function("trigger?", method!(trigger, -1))?;
    module.define_module_function("repeat?", method!(repeat, -1))?;
    module.define_module_function("release?", method!(release, -1))?;
    module.define_module_function("count", method!(count, -1))?;
    module.define_module_function("time?", method!(time, -1))?;
    module.define_module_function("pressex?", method!(press_ex, -1))?;
    module.define_module_function("triggerex?", method!(trigger_ex, -1))?;
    module.define_module_function("repeatex?", method!(repeat_ex, -1))?;
    module.define_module_function("releaseex?", method!(release_ex, -1))?;
    module.define_module_function("repeatcount", method!(repeat_count_ex, -1))?;
    module.define_module_function("timeex?", method!(time_ex, -1))?;
    module.define_module_function("dir4", method!(dir4, -1))?;
    module.define_module_function("dir8", method!(dir8, -1))?;

    module.define_module_function("mouse_x", method!(mouse_x, -1))?;
    module.define_module_function("mouse_y", method!(mouse_y, -1))?;
    module.define_module_function("scroll_v", method!(scroll_v, -1))?;
    module.define_module_function("mouse_in_window", method!(mouse_in_window, -1))?;
    module.define_module_function("mouse_in_window?", method!(mouse_in_window, -1))?;

    module.define_module_function("raw_key_states", method!(raw_key_states, -1))?;

    let controller = module.define_module("Controller")?;
    controller.define_module_function("connected?", method!(controller_connected, -1))?;
    controller.define_module_function("name", method!(controller_name, -1))?;
    controller.define_module_function("power_level", method!(controller_power_level, -1))?;
    controller.define_module_function("axes_left", method!(axes_left, -1))?;
    controller.define_module_function("axes_right", method!(axes_right, -1))?;
    controller.define_module_function("axes_trigger", method!(axes_trigger, -1))?;
    controller.define_module_function("raw_button_states", method!(raw_button_states, -1))?;
    controller.define_module_function("raw_axes", method!(raw_axes, -1))?;
    controller.define_module_function("pressex?", method!(pad_press_ex, -1))?;
    controller.define_module_function("triggerex?", method!(pad_trigger_ex, -1))?;
    controller.define_module_function("repeatex?", method!(pad_repeat_ex, -1))?;
    controller.define_module_function("releaseex?", method!(pad_release_ex, -1))?;
    controller.define_module_function("repeatcount", method!(pad_repeat_count, -1))?;
    controller.define_module_function("timeex?", method!(pad_time_ex, -1))?;

    module.define_module_function("text_input", method!(text_input_get, -1))?;
    module.define_module_function("text_input=", method!(text_input_set, -1))?;
    module.define_module_function("gets", method!(gets, -1))?;
    module.define_module_function("clipboard", method!(clipboard_get, -1))?;
    module.define_module_function("clipboard=", method!(clipboard_set, -1))?;

    define_buttons(ruby, &module)
}

/// The button constants (`buttonCodes` in input-binding.cpp).
fn define_buttons(ruby: &Ruby, module: &magnus::RModule) -> Result<(), Error> {
    if unsafe { (engine().rgss_version)() } >= 3 {
        let hash = ruby.hash_new();
        for (name, code) in BUTTON_CODES {
            let symbol = ruby.to_symbol(name);
            module.const_set(*name, symbol)?;
            hash.aset(symbol, *code)?;
        }
        // rb_iv_set(module, "buttoncodes", hash): a hidden instance variable.
        unsafe {
            rb_sys::rb_iv_set(
                module.as_raw(),
                BUTTON_HASH.as_ptr() as *const c_char,
                hash.as_raw(),
            )
        };
    } else {
        for (name, code) in BUTTON_CODES {
            module.const_set(*name, *code)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_table_has_the_headers_layout() {
        let word = std::mem::size_of::<usize>();
        // 42 function pointers, one per field of MkxpzEngineInput (measured in C).
        assert_eq!(std::mem::size_of::<EngineInput>(), 42 * word);
    }

    #[test]
    fn the_button_codes_are_the_engines_enum() {
        let find = |name: &str| {
            BUTTON_CODES
                .iter()
                .find(|(n, _)| *n == name)
                .map(|(_, v)| *v)
        };
        assert_eq!(find("DOWN"), Some(2));
        assert_eq!(find("A"), Some(11));
        assert_eq!(find("C"), Some(13));
        assert_eq!(find("F9"), Some(29));
        assert_eq!(find("MOUSEX2"), Some(42));
        assert_eq!(find("NOPE"), None);
        assert_eq!(BUTTON_CODES.len(), 25);
    }

    #[test]
    fn a_fixnum_is_the_only_integer_that_is_a_button() {
        // A Fixnum is tagged with its low bit; Symbols, nil and Floats are not.
        assert!(is_fixnum(unsafe { Value::from_raw(3) }));
        assert!(!is_fixnum(unsafe { Value::from_raw(0) }));
        assert!(!is_fixnum(unsafe { Value::from_raw(8) }));
    }

    #[test]
    fn the_axis_scale_is_the_engines() {
        assert_eq!(AXIS_SCALE, 32767.0);
        assert_eq!(f64::from(32767i16) / AXIS_SCALE, 1.0);
    }
}
