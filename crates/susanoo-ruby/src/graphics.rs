//! `Graphics`: the module functions of `runtime/mkxp-z/binding/
//! graphics-binding.cpp`, written in Rust.
//!
//! The module is the engine's ([`EngineRubyGraphics`]): each function parses
//! its arguments, raises what the C++ raised and calls the engine's one entry,
//! [`EngineRubyGraphics::call`], which is where the render lock, the GVL
//! handover and the snapshot's Bitmap live. That table is the host's own Rust
//! now (`crates/susanoo-app/src/graphics_engine.rs`'s `RUBY_GRAPHICS`); the C++
//! header and the file that kept the entry (`binding/ruby-bootstrap.cpp`) are
//! gone. The frame clock, the fade and
//! transition arithmetic and the screen geometry are not here and not there
//! either: the engine asks the host for them (`crates/susanoo-app/src/
//! graphics_host.rs`), so this file adds no path of its own.
//!
//! Behaviour kept from the C++:
//! - every function is defined with arity -1 and `_rb_define_module_function`,
//!   so it is both a module function and a private instance method; getters
//!   ignore the arguments they are given.
//! - `update`, `freeze`, `wait`, `fadeout`, `fadein`, `frame_reset`,
//!   `__reset__`, `resize_screen`, `resize_window`, `center`, `play_movie` and
//!   `screenshot` return nil; the value functions return what the engine holds.
//! - `transition(duration = 8, filename = "", vague = 40)`: the filename must
//!   be a String (`Argument 1: Expected string`), the other two fixnums.
//! - `screenshot(filename)` takes exactly one argument and converts it as
//!   `SafeStringValue` did; `play_movie(filename, volume = 100, skippable =
//!   nil)` takes one to three.
//! - a property setter returns the value it took, coerced: an Integer for the
//!   integer properties, `true`/`false` for the boolean ones and a Float for
//!   `scale`; a getter returns the engine's value in the same shape.
//! - there is no `update(skip)` and no `save_screenshot` in this engine's
//!   binding, and none is added here.
//! - no function raises for being called from another thread: the engine has
//!   no such error (see the header).
//!
//! One difference from the C++ file: the engine's call answers with a failure
//! (`MkxpzRubyFailure`) instead of raising, so the Ruby exception is raised
//! here ([`crate::exceptions`]) and no `longjmp` passes a Rust frame.

use std::ffi::{CString, c_char};
use std::sync::OnceLock;

use magnus::rb_sys::AsRawValue;
use magnus::{Error, RString, Ruby, Value, method, prelude::*};
use rb_sys::VALUE;

use crate::binding::{self, ArgError};
use crate::engine_module::{self, RubyFailure};

/// `MkxpzEngineRubyGraphics` (`runtime/mkxp-z/src/susanoo-host-ruby-graphics.h`):
/// the engine's half of this module, one call.
#[repr(C)]
pub struct EngineRubyGraphics {
    /// One operation of the engine's `Graphics` (`MKXPZ_RUBY_GRA_*`): `a`, `b`
    /// and `c` are its numbers, `name` the path it takes (or nothing), `out`
    /// its answer. 0 when it ran; otherwise the engine's `Exception` was caught
    /// into `failure` for Rust to raise.
    pub call: unsafe extern "C" fn(
        op: i32,
        a: f64,
        b: f64,
        c: f64,
        name: *const c_char,
        out: *mut f64,
        failure: *mut RubyFailure,
    ) -> i32,
}

/// `MKXPZ_RUBY_GRA_*`: the operations `call` names, in the header's order.
pub mod op {
    pub const DELTA: i32 = 0;
    pub const AVERAGE_FRAME_RATE: i32 = 1;
    pub const UPDATE: i32 = 2;
    pub const FREEZE: i32 = 3;
    pub const FRAME_RESET: i32 = 4;
    pub const RESET: i32 = 5;
    pub const CENTER: i32 = 6;
    pub const TRANSITION: i32 = 7;
    pub const WAIT: i32 = 8;
    pub const FADEOUT: i32 = 9;
    pub const FADEIN: i32 = 10;
    pub const WIDTH: i32 = 11;
    pub const HEIGHT: i32 = 12;
    pub const DISPLAY_WIDTH: i32 = 13;
    pub const DISPLAY_HEIGHT: i32 = 14;
    pub const SNAP_TO_BITMAP: i32 = 15;
    pub const RESIZE_SCREEN: i32 = 16;
    pub const RESIZE_WINDOW: i32 = 17;
    pub const PLAY_MOVIE: i32 = 18;
    pub const SCREENSHOT: i32 = 19;
    pub const GET_PROPERTY: i32 = 20;
    pub const SET_PROPERTY: i32 = 21;
    /// `MKXPZ_RUBY_GRA_OP_COUNT`: how many there are. The engine's table of
    /// their lock and GVL rules is the same length.
    pub const COUNT: i32 = 22;
}

/// `MKXPZ_RUBY_GRA_*`: the properties `get_property` / `set_property` name.
pub mod property {
    pub const FRAME_RATE: i32 = 0;
    pub const FRAME_COUNT: i32 = 1;
    pub const BRIGHTNESS: i32 = 2;
    pub const FULLSCREEN: i32 = 3;
    pub const SHOW_CURSOR: i32 = 4;
    pub const SCALE: i32 = 5;
    pub const FRAMESKIP: i32 = 6;
    pub const FIXED_ASPECT_RATIO: i32 = 7;
    pub const SMOOTH_SCALING: i32 = 8;
    pub const INTEGER_SCALING: i32 = 9;
    pub const LAST_MILE_SCALING: i32 = 10;
    pub const THREAD_SAFE: i32 = 11;
}

static ENGINE: OnceLock<&'static EngineRubyGraphics> = OnceLock::new();

/// Installs the engine's Graphics table. The first table installed is kept.
pub fn install(table: &'static EngineRubyGraphics) {
    let _ = ENGINE.set(table);
}

/// The installed table. Calling a function before [`install`] is a host bug.
fn table() -> &'static EngineRubyGraphics {
    ENGINE
        .get()
        .copied()
        .expect("susanoo-ruby: the engine's Graphics table is not installed")
}

/// One call of the engine's `Graphics`. The engine catches what it raises into
/// `failure` — it never raises across the ABI — and Rust raises here, with the
/// class the engine's `Exception::Type` names.
fn engine(ruby: &Ruby, op: i32, a: f64, b: f64, c: f64, name: *const c_char) -> Result<f64, Error> {
    let mut out = 0.0;
    let mut failure = RubyFailure::none();
    let status = unsafe { (table().call)(op, a, b, c, name, &mut out, &mut failure) };
    if status != 0 {
        engine_module::failure_error(ruby, failure)?;
        // A failure the engine did not explain: the C++ binding could not do
        // this either, and silence here would return a made-up value.
        return Err(Error::new(
            ruby.exception_runtime_error(),
            "Graphics: the engine failed without a reason",
        ));
    }
    Ok(out)
}

/// [`engine`] for an operation with no answer.
fn engine_nothing(ruby: &Ruby, op: i32, a: f64, b: f64, c: f64) -> Result<(), Error> {
    engine(ruby, op, a, b, c, std::ptr::null()).map(|_| ())
}

/// `rb_scan_args`'s count: `required` to `required + optional`, with Ruby's own
/// message — `(given N, expected 1..3)` for a range, `(given N, expected 1)`
/// when there is no optional argument, because `rb_error_arity` names a single
/// expectation when the range is one number wide.
fn scan_args(ruby: &Ruby, given: usize, required: usize, optional: usize) -> Result<(), Error> {
    let counted = if optional == 0 {
        binding::arity(given, required)
    } else {
        binding::arity_range(given, required, required + optional)
    };
    counted.map_err(|error| binding::arg_error(ruby, error))
}

/// `SafeStringValue`: a String, or something that converts to one; Ruby raises
/// its own TypeError for the rest.
fn to_string(ruby: &Ruby, value: Value) -> Result<RString, Error> {
    let mut raw = value.as_raw();
    let converted =
        binding::protect_raw(|| unsafe { rb_sys::rb_string_value(&mut raw as *mut VALUE) })?;
    RString::from_value(converted).ok_or_else(|| {
        Error::new(
            ruby.exception_type_error(),
            "no implicit conversion into String",
        )
    })
}

/// `rb_bool_arg`: true, false and nil; anything else is
/// `Argument N: Expected bool` (the C++ passed 0 for the position).
fn bool_arg(ruby: &Ruby, value: Value) -> Result<bool, Error> {
    let raw = value.as_raw();
    if raw == rb_sys::ruby_special_consts::RUBY_Qtrue as VALUE {
        Ok(true)
    } else if raw == rb_sys::ruby_special_consts::RUBY_Qfalse as VALUE
        || raw == rb_sys::ruby_special_consts::RUBY_Qnil as VALUE
    {
        Ok(false)
    } else {
        Err(binding::arg_error(
            ruby,
            ArgError::WrongType {
                position: 0,
                expected: "bool",
            },
        ))
    }
}

/// A path as the engine takes it: the bytes up to the first NUL, which is
/// where `RSTRING_PTR` ended for the C string the engine reads.
fn c_string(string: &RString) -> CString {
    let bytes = unsafe { string.as_slice() };
    let end = bytes
        .iter()
        .position(|byte| *byte == 0)
        .unwrap_or(bytes.len());
    CString::new(&bytes[..end]).unwrap_or_default()
}

/* The functions that wait for the render thread ------------------------------ */

fn delta(ruby: &Ruby, _module: Value, _argv: &[Value]) -> Result<f64, Error> {
    engine(ruby, op::DELTA, 0.0, 0.0, 0.0, std::ptr::null())
}

fn average_frame_rate(ruby: &Ruby, _module: Value, _argv: &[Value]) -> Result<f64, Error> {
    engine(
        ruby,
        op::AVERAGE_FRAME_RATE,
        0.0,
        0.0,
        0.0,
        std::ptr::null(),
    )
}

fn update(ruby: &Ruby, module: Value, _argv: &[Value]) -> Result<Value, Error> {
    engine_nothing(ruby, op::UPDATE, 0.0, 0.0, 0.0)?;
    let callback = crate::scene::ivar_get(module, "__susanoo_after_update")?;
    if !callback.is_nil() {
        callback.funcall::<_, _, Value>("call", ())?;
    }
    Ok(ruby.qnil().as_value())
}

/// The trusted host preload's post-update hook. Keeping the hook here avoids
/// wrapping `Graphics.update` in a Ruby method: on CRuby/WASI, suspending a
/// fiber through such a wrapper leaks machine-stack space on every frame.
fn after_update(ruby: &Ruby, module: Value, argv: &[Value]) -> Result<Value, Error> {
    scan_args(ruby, argv.len(), 0, 0)?;
    let callback = ruby.block_proc()?;
    crate::scene::ivar_set(module, "__susanoo_after_update", callback.as_value())?;
    Ok(ruby.qnil().as_value())
}

fn freeze_frame(ruby: &Ruby, _module: Value, _argv: &[Value]) -> Result<Value, Error> {
    engine_nothing(ruby, op::FREEZE, 0.0, 0.0, 0.0)?;
    Ok(ruby.qnil().as_value())
}

/// `Graphics.transition(|izi)`: duration, then a transition bitmap's path, then
/// the vagueness.
fn transition(ruby: &Ruby, _module: Value, argv: &[Value]) -> Result<Value, Error> {
    let args = binding::scan(ruby, argv, "|iSi")?;
    let duration = if args.is_empty() { 8 } else { args.int(0) };
    let filename = args.string(1);
    let path = filename.as_ref().map(c_string).unwrap_or_default();
    let vague = if args.len() > 2 { args.int(2) } else { 40 };
    engine(
        ruby,
        op::TRANSITION,
        duration as f64,
        vague as f64,
        0.0,
        path.as_ptr(),
    )?;
    Ok(ruby.qnil().as_value())
}

fn frame_reset(ruby: &Ruby, _module: Value, _argv: &[Value]) -> Result<Value, Error> {
    engine_nothing(ruby, op::FRAME_RESET, 0.0, 0.0, 0.0)?;
    Ok(ruby.qnil().as_value())
}

fn reset(ruby: &Ruby, _module: Value, _argv: &[Value]) -> Result<Value, Error> {
    engine_nothing(ruby, op::RESET, 0.0, 0.0, 0.0)?;
    Ok(ruby.qnil().as_value())
}

fn wait(ruby: &Ruby, _module: Value, argv: &[Value]) -> Result<Value, Error> {
    let args = binding::scan(ruby, argv, "i")?;
    engine_nothing(ruby, op::WAIT, args.int(0) as f64, 0.0, 0.0)?;
    Ok(ruby.qnil().as_value())
}

fn fadeout(ruby: &Ruby, _module: Value, argv: &[Value]) -> Result<Value, Error> {
    let args = binding::scan(ruby, argv, "i")?;
    engine_nothing(ruby, op::FADEOUT, args.int(0) as f64, 0.0, 0.0)?;
    Ok(ruby.qnil().as_value())
}

fn fadein(ruby: &Ruby, _module: Value, argv: &[Value]) -> Result<Value, Error> {
    let args = binding::scan(ruby, argv, "i")?;
    engine_nothing(ruby, op::FADEIN, args.int(0) as f64, 0.0, 0.0)?;
    Ok(ruby.qnil().as_value())
}

/// `Graphics.screenshot(path)`: exactly one argument, converted as
/// `SafeStringValue` converted it.
fn screenshot(ruby: &Ruby, _module: Value, argv: &[Value]) -> Result<Value, Error> {
    scan_args(ruby, argv.len(), 1, 0)?;
    let filename = to_string(ruby, argv[0])?;
    let path = c_string(&filename);
    engine(ruby, op::SCREENSHOT, 0.0, 0.0, 0.0, path.as_ptr())?;
    Ok(ruby.qnil().as_value())
}

/// `Graphics.play_movie(path, volume = 100, skippable = nil)`.
fn play_movie(ruby: &Ruby, _module: Value, argv: &[Value]) -> Result<Value, Error> {
    scan_args(ruby, argv.len(), 1, 2)?;
    let filename = to_string(ruby, argv[0])?;
    let volume = match argv.get(1) {
        Some(value) if !value.is_nil() => binding::num2int(*value)?,
        _ => 100,
    };
    let skippable = match argv.get(2) {
        Some(value) => bool_arg(ruby, *value)?,
        None => false,
    };
    let path = c_string(&filename);
    engine(
        ruby,
        op::PLAY_MOVIE,
        volume as f64,
        i32::from(skippable) as f64,
        0.0,
        path.as_ptr(),
    )?;
    Ok(ruby.qnil().as_value())
}

/* The functions that return at once ------------------------------------------ */

fn width(ruby: &Ruby, _module: Value, _argv: &[Value]) -> Result<i64, Error> {
    engine(ruby, op::WIDTH, 0.0, 0.0, 0.0, std::ptr::null()).map(|value| value as i64)
}

fn height(ruby: &Ruby, _module: Value, _argv: &[Value]) -> Result<i64, Error> {
    engine(ruby, op::HEIGHT, 0.0, 0.0, 0.0, std::ptr::null()).map(|value| value as i64)
}

fn display_width(ruby: &Ruby, _module: Value, _argv: &[Value]) -> Result<i64, Error> {
    engine(ruby, op::DISPLAY_WIDTH, 0.0, 0.0, 0.0, std::ptr::null()).map(|value| value as i64)
}

fn display_height(ruby: &Ruby, _module: Value, _argv: &[Value]) -> Result<i64, Error> {
    engine(ruby, op::DISPLAY_HEIGHT, 0.0, 0.0, 0.0, std::ptr::null()).map(|value| value as i64)
}

/// `Graphics.snap_to_bitmap`: the engine makes the host bitmap and answers its
/// id; the Ruby object that holds it (its typed data and its ivars) is
/// `crate::bitmap`'s.
fn snap_to_bitmap(ruby: &Ruby, _module: Value, _argv: &[Value]) -> Result<Value, Error> {
    let id = engine(ruby, op::SNAP_TO_BITMAP, 0.0, 0.0, 0.0, std::ptr::null())?;
    crate::bitmap::wrap_snapshot(ruby, id as i32)
}

fn resize_screen(ruby: &Ruby, _module: Value, argv: &[Value]) -> Result<Value, Error> {
    let args = binding::scan(ruby, argv, "ii")?;
    engine_nothing(
        ruby,
        op::RESIZE_SCREEN,
        args.int(0) as f64,
        args.int(1) as f64,
        0.0,
    )?;
    Ok(ruby.qnil().as_value())
}

/// `Graphics.resize_window(width, height, center = false)`.
fn resize_window(ruby: &Ruby, _module: Value, argv: &[Value]) -> Result<Value, Error> {
    let args = binding::scan(ruby, argv, "ii|b")?;
    let center = args.len() > 2 && binding::argument_bool(&args, 2);
    engine_nothing(
        ruby,
        op::RESIZE_WINDOW,
        args.int(0) as f64,
        args.int(1) as f64,
        i32::from(center) as f64,
    )?;
    Ok(ruby.qnil().as_value())
}

fn center(ruby: &Ruby, _module: Value, _argv: &[Value]) -> Result<Value, Error> {
    engine_nothing(ruby, op::CENTER, 0.0, 0.0, 0.0)?;
    Ok(ruby.qnil().as_value())
}

/* The properties ------------------------------------------------------------- */

/// The integer properties: `frame_rate`, `frame_count`, `brightness` and
/// `smooth_scaling`. The setter returns the fixnum it took.
macro_rules! int_property {
    ($get:ident, $set:ident, $which:expr) => {
        fn $get(ruby: &Ruby, _module: Value, _argv: &[Value]) -> Result<i64, Error> {
            engine(
                ruby,
                op::GET_PROPERTY,
                $which as f64,
                0.0,
                0.0,
                std::ptr::null(),
            )
            .map(|value| value as i64)
        }
        fn $set(ruby: &Ruby, _module: Value, argv: &[Value]) -> Result<i64, Error> {
            let args = binding::scan(ruby, argv, "i")?;
            let value = args.int(0);
            engine_nothing(ruby, op::SET_PROPERTY, $which as f64, value as f64, 0.0)?;
            Ok(value as i64)
        }
    };
}

/// The boolean properties, whose setters return the boolean they took.
macro_rules! bool_property {
    ($get:ident, $set:ident, $which:expr) => {
        fn $get(ruby: &Ruby, _module: Value, _argv: &[Value]) -> Result<bool, Error> {
            engine(
                ruby,
                op::GET_PROPERTY,
                $which as f64,
                0.0,
                0.0,
                std::ptr::null(),
            )
            .map(|value| value != 0.0)
        }
        fn $set(ruby: &Ruby, _module: Value, argv: &[Value]) -> Result<bool, Error> {
            let args = binding::scan(ruby, argv, "b")?;
            let value = binding::argument_bool(&args, 0);
            engine_nothing(
                ruby,
                op::SET_PROPERTY,
                $which as f64,
                i32::from(value) as f64,
                0.0,
            )?;
            Ok(value)
        }
    };
}

/// `scale`, the one double property: its setter returns the Float it took.
macro_rules! float_property {
    ($get:ident, $set:ident, $which:expr) => {
        fn $get(ruby: &Ruby, _module: Value, _argv: &[Value]) -> Result<f64, Error> {
            engine(
                ruby,
                op::GET_PROPERTY,
                $which as f64,
                0.0,
                0.0,
                std::ptr::null(),
            )
        }
        fn $set(ruby: &Ruby, _module: Value, argv: &[Value]) -> Result<f64, Error> {
            let args = binding::scan(ruby, argv, "f")?;
            let value = args.float(0);
            engine_nothing(ruby, op::SET_PROPERTY, $which as f64, value, 0.0)?;
            Ok(value)
        }
    };
}

int_property!(get_frame_rate, set_frame_rate, property::FRAME_RATE);
int_property!(get_frame_count, set_frame_count, property::FRAME_COUNT);
int_property!(get_brightness, set_brightness, property::BRIGHTNESS);
int_property!(
    get_smooth_scaling,
    set_smooth_scaling,
    property::SMOOTH_SCALING
);

bool_property!(get_fullscreen, set_fullscreen, property::FULLSCREEN);
bool_property!(get_show_cursor, set_show_cursor, property::SHOW_CURSOR);
bool_property!(get_frameskip, set_frameskip, property::FRAMESKIP);
bool_property!(
    get_fixed_aspect_ratio,
    set_fixed_aspect_ratio,
    property::FIXED_ASPECT_RATIO
);
bool_property!(
    get_integer_scaling,
    set_integer_scaling,
    property::INTEGER_SCALING
);
bool_property!(
    get_last_mile_scaling,
    set_last_mile_scaling,
    property::LAST_MILE_SCALING
);
bool_property!(get_thread_safe, set_thread_safe, property::THREAD_SAFE);

float_property!(get_scale, set_scale, property::SCALE);

/// Defines the module and its functions.
pub fn define(ruby: &Ruby) -> Result<(), Error> {
    let graphics = ruby.define_module("Graphics")?;

    graphics.define_module_function("delta", method!(delta, -1))?;
    graphics.define_module_function("update", method!(update, -1))?;
    graphics.define_module_function("__susanoo_after_update", method!(after_update, -1))?;
    graphics.define_module_function("freeze", method!(freeze_frame, -1))?;
    graphics.define_module_function("transition", method!(transition, -1))?;
    graphics.define_module_function("frame_reset", method!(frame_reset, -1))?;
    graphics.define_module_function("screenshot", method!(screenshot, -1))?;
    graphics.define_module_function("__reset__", method!(reset, -1))?;

    graphics.define_module_function("frame_rate", method!(get_frame_rate, -1))?;
    graphics.define_module_function("frame_rate=", method!(set_frame_rate, -1))?;
    graphics.define_module_function("frame_count", method!(get_frame_count, -1))?;
    graphics.define_module_function("frame_count=", method!(set_frame_count, -1))?;
    graphics.define_module_function("average_frame_rate", method!(average_frame_rate, -1))?;

    graphics.define_module_function("width", method!(width, -1))?;
    graphics.define_module_function("height", method!(height, -1))?;
    graphics.define_module_function("display_width", method!(display_width, -1))?;
    graphics.define_module_function("display_height", method!(display_height, -1))?;
    graphics.define_module_function("wait", method!(wait, -1))?;
    graphics.define_module_function("fadeout", method!(fadeout, -1))?;
    graphics.define_module_function("fadein", method!(fadein, -1))?;
    graphics.define_module_function("snap_to_bitmap", method!(snap_to_bitmap, -1))?;
    graphics.define_module_function("resize_screen", method!(resize_screen, -1))?;
    graphics.define_module_function("resize_window", method!(resize_window, -1))?;
    graphics.define_module_function("center", method!(center, -1))?;

    graphics.define_module_function("brightness", method!(get_brightness, -1))?;
    graphics.define_module_function("brightness=", method!(set_brightness, -1))?;

    graphics.define_module_function("play_movie", method!(play_movie, -1))?;

    graphics.define_module_function("fullscreen", method!(get_fullscreen, -1))?;
    graphics.define_module_function("fullscreen=", method!(set_fullscreen, -1))?;
    graphics.define_module_function("show_cursor", method!(get_show_cursor, -1))?;
    graphics.define_module_function("show_cursor=", method!(set_show_cursor, -1))?;
    graphics.define_module_function("scale", method!(get_scale, -1))?;
    graphics.define_module_function("scale=", method!(set_scale, -1))?;
    graphics.define_module_function("frameskip", method!(get_frameskip, -1))?;
    graphics.define_module_function("frameskip=", method!(set_frameskip, -1))?;
    graphics.define_module_function("fixed_aspect_ratio", method!(get_fixed_aspect_ratio, -1))?;
    graphics.define_module_function("fixed_aspect_ratio=", method!(set_fixed_aspect_ratio, -1))?;
    graphics.define_module_function("smooth_scaling", method!(get_smooth_scaling, -1))?;
    graphics.define_module_function("smooth_scaling=", method!(set_smooth_scaling, -1))?;
    graphics.define_module_function("integer_scaling", method!(get_integer_scaling, -1))?;
    graphics.define_module_function("integer_scaling=", method!(set_integer_scaling, -1))?;
    graphics.define_module_function("last_mile_scaling", method!(get_last_mile_scaling, -1))?;
    graphics.define_module_function("last_mile_scaling=", method!(set_last_mile_scaling, -1))?;
    graphics.define_module_function("thread_safe", method!(get_thread_safe, -1))?;
    graphics.define_module_function("thread_safe=", method!(set_thread_safe, -1))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::{offset_of, size_of};

    /// The header's layout: one function pointer.
    #[test]
    fn the_table_has_the_headers_layout() {
        let word = size_of::<usize>();
        assert_eq!(size_of::<EngineRubyGraphics>(), word);
        assert_eq!(offset_of!(EngineRubyGraphics, call), 0);
    }

    /// The operations and the properties are the header's numbers.
    #[test]
    fn the_operations_are_the_headers_numbers() {
        use op::*;
        assert_eq!((DELTA, AVERAGE_FRAME_RATE, UPDATE), (0, 1, 2));
        assert_eq!((FREEZE, FRAME_RESET, RESET, CENTER), (3, 4, 5, 6));
        assert_eq!((TRANSITION, WAIT, FADEOUT, FADEIN), (7, 8, 9, 10));
        assert_eq!(
            (WIDTH, HEIGHT, DISPLAY_WIDTH, DISPLAY_HEIGHT),
            (11, 12, 13, 14)
        );
        assert_eq!((SNAP_TO_BITMAP, RESIZE_SCREEN, RESIZE_WINDOW), (15, 16, 17));
        assert_eq!((PLAY_MOVIE, SCREENSHOT), (18, 19));
        assert_eq!((GET_PROPERTY, SET_PROPERTY), (20, 21));
        assert_eq!(COUNT, SET_PROPERTY + 1);
    }

    #[test]
    fn the_properties_are_the_headers_numbers() {
        use property::*;
        assert_eq!(FRAME_RATE, 0);
        assert_eq!(FRAME_COUNT, 1);
        assert_eq!(BRIGHTNESS, 2);
        assert_eq!(SCALE, 5);
        assert_eq!(SMOOTH_SCALING, 8);
        assert_eq!(THREAD_SAFE, 11);
    }

    /// `rb_scan_args`'s counts, whose messages Ruby writes.
    #[test]
    fn the_argument_counts_are_scans() {
        // play_movie: 1..3
        assert!(binding::arity_range(1, 1, 3).is_ok());
        assert!(binding::arity_range(3, 1, 3).is_ok());
        let missing = binding::arity_range(0, 1, 3).unwrap_err();
        assert_eq!(
            missing.message(),
            "wrong number of arguments (given 0, expected 1..3)"
        );
        // screenshot: exactly 1, which `rb_error_arity` states as one number
        let extra = binding::arity(2, 1).unwrap_err();
        assert_eq!(
            extra.message(),
            "wrong number of arguments (given 2, expected 1)"
        );
    }

    /// The path the engine reads ends at its first NUL, as `RSTRING_PTR` did.
    #[test]
    fn a_path_ends_at_its_first_nul() {
        assert_eq!(c_string_bytes(b"a.png"), b"a.png");
        assert_eq!(c_string_bytes(b"a\0b"), b"a");
    }

    fn c_string_bytes(bytes: &[u8]) -> &[u8] {
        let end = bytes
            .iter()
            .position(|byte| *byte == 0)
            .unwrap_or(bytes.len());
        &bytes[..end]
    }
}
