//! The `Audio` module: the functions of `runtime/mkxp-z/binding/audio-binding.cpp`,
//! written in Rust.
//!
//! Playback is the host's (`MkxpzHostAudio`); this module is the Ruby surface
//! over the Audio object (`susanoo-app`'s `audio.rs`), reached through the
//! table `EngineAudio` below. What Rust decides here is what the C++ decided
//! in the binding: the arguments and their defaults, the `-127` ("every track")
//! that a `nil` track means, and the exception a failed call raises.
//!
//! Every function is a module function with arity -1, as `rb_define_module_
//! function` with `-1` defines them, so the arguments are scanned here and the
//! messages are the foundation's. The module surface is the same as the C++
//! one's: the same names, the same arities, and the same return values (`nil`
//! for play and stop, the volume and the position as numbers).

use std::ffi::{CString, c_char, c_int};
use std::sync::OnceLock;

use magnus::{Error, RString, Ruby, Value, method, prelude::*};

use crate::binding::{self, Args};
use crate::status;

/// The Audio object's calls: one function per Ruby Audio method, each returning
/// 0 or `1 + RbException` (see `status`).
#[repr(C)]
pub struct EngineAudio {
    pub bgm_play: unsafe extern "C" fn(*const c_char, c_int, c_int, f64, c_int) -> c_int,
    pub bgm_stop: unsafe extern "C" fn(c_int) -> c_int,
    pub bgm_fade: unsafe extern "C" fn(c_int, c_int) -> c_int,
    pub bgm_volume: unsafe extern "C" fn(c_int, *mut c_int) -> c_int,
    pub bgm_set_volume: unsafe extern "C" fn(c_int, c_int) -> c_int,
    pub bgm_pos: unsafe extern "C" fn(c_int, *mut f64) -> c_int,
    pub bgs_play: unsafe extern "C" fn(*const c_char, c_int, c_int, f64) -> c_int,
    pub bgs_stop: unsafe extern "C" fn() -> c_int,
    pub bgs_fade: unsafe extern "C" fn(c_int) -> c_int,
    pub bgs_pos: unsafe extern "C" fn(*mut f64) -> c_int,
    pub me_play: unsafe extern "C" fn(*const c_char, c_int, c_int) -> c_int,
    pub me_stop: unsafe extern "C" fn() -> c_int,
    pub me_fade: unsafe extern "C" fn(c_int) -> c_int,
    pub se_play: unsafe extern "C" fn(*const c_char, c_int, c_int) -> c_int,
    pub se_stop: unsafe extern "C" fn() -> c_int,
    pub setup_midi: unsafe extern "C" fn() -> c_int,
    pub reset: unsafe extern "C" fn() -> c_int,
    pub error: unsafe extern "C" fn() -> *const c_char,
}

static ENGINE: OnceLock<&'static EngineAudio> = OnceLock::new();

/// Hands the engine's Audio table to the Rust module. Called once, before the
/// classes are defined (see `susanoo-app`'s engine loader).
pub fn install(table: &'static EngineAudio) {
    let _ = ENGINE.set(table);
}

/// The installed table. Calling a method before [`install`] is a host bug.
fn engine() -> &'static EngineAudio {
    ENGINE
        .get()
        .copied()
        .expect("susanoo-ruby: the engine's Audio table is not installed")
}

/// The track a `nil` (or no) track argument means: every track.
pub const EVERY_TRACK: c_int = -127;

/// `MAYBE_NIL_TRACK`: `nil` is every track, anything else is `NUM2INT`.
pub fn track_of(ruby: &Ruby, track: Option<Value>) -> Result<c_int, Error> {
    let _ = ruby;
    match track {
        Some(value) if !value.is_nil() => binding::num2int(value),
        _ => Ok(EVERY_TRACK),
    }
}

/// An optional integer argument: its value when it was given, else `default`.
fn opt_int(args: &Args, index: usize, default: c_int) -> c_int {
    if index < args.len() {
        args.int(index)
    } else {
        default
    }
}

/// An optional float argument: its value when it was given, else `default`.
fn opt_float(args: &Args, index: usize, default: f64) -> f64 {
    args.float_or(index, default)
}

/// A file name for the engine: the bytes of the Ruby string up to a NUL, as the
/// C `const char *` the C++ received (`RSTRING_PTR`).
fn name_of(name: Option<RString>) -> CString {
    let Some(name) = name else {
        return CString::default();
    };
    // SAFETY: the bytes are copied out at once, before any other Ruby call.
    let bytes = unsafe { name.as_slice() };
    let end = bytes
        .iter()
        .position(|byte| *byte == 0)
        .unwrap_or(bytes.len());
    CString::new(&bytes[..end]).unwrap_or_default()
}

/// The result of an engine call that returns nothing: `nil`, or the error.
fn done(
    ruby: &Ruby,
    status: c_int,
    error: unsafe extern "C" fn() -> *const c_char,
) -> Result<Value, Error> {
    status::check(ruby, status, error)?;
    Ok(ruby.qnil().as_value())
}

fn error_of() -> unsafe extern "C" fn() -> *const c_char {
    engine().error
}

// --- BGM ----------------------------------------------------------------------

/// `bgm_play(name, volume = 100, pitch = 100, pos = 0.0, track = nil)`.
fn bgm_play(ruby: &Ruby, _this: Value, argv: &[Value]) -> Result<Value, Error> {
    let args = binding::scan(ruby, argv, "s|iifo")?;
    let name = name_of(args.string(0));
    let volume = opt_int(&args, 1, 100);
    let pitch = opt_int(&args, 2, 100);
    let pos = opt_float(&args, 3, 0.0);
    let track = track_of(ruby, args.value(4))?;
    let status = unsafe { (engine().bgm_play)(name.as_ptr(), volume, pitch, pos, track) };
    done(ruby, status, error_of())
}

/// `bgm_stop(track = nil)`: unguarded in the C++, so a failing track raises the
/// same exception here (see the report).
fn bgm_stop(ruby: &Ruby, _this: Value, argv: &[Value]) -> Result<Value, Error> {
    let args = binding::scan(ruby, argv, "|o")?;
    let track = track_of(ruby, args.value(0))?;
    let status = unsafe { (engine().bgm_stop)(track) };
    done(ruby, status, error_of())
}

/// `bgm_fade(time, track = nil)`.
fn bgm_fade(ruby: &Ruby, _this: Value, argv: &[Value]) -> Result<Value, Error> {
    let args = binding::scan(ruby, argv, "i|o")?;
    let time = args.int(0);
    let track = track_of(ruby, args.value(1))?;
    let status = unsafe { (engine().bgm_fade)(time, track) };
    done(ruby, status, error_of())
}

/// `bgm_volume(track = nil)`: the volume, as an Integer.
fn bgm_volume(ruby: &Ruby, _this: Value, argv: &[Value]) -> Result<Value, Error> {
    let args = binding::scan(ruby, argv, "|o")?;
    let track = track_of(ruby, args.value(0))?;
    let mut volume: c_int = 0;
    let status = unsafe { (engine().bgm_volume)(track, &mut volume) };
    status::check(ruby, status, error_of())?;
    Ok(ruby.integer_from_i64(volume as i64).as_value())
}

/// `bgm_set_volume(volume, track = nil)`.
fn bgm_set_volume(ruby: &Ruby, _this: Value, argv: &[Value]) -> Result<Value, Error> {
    let args = binding::scan(ruby, argv, "i|o")?;
    let volume = args.int(0);
    let track = track_of(ruby, args.value(1))?;
    let status = unsafe { (engine().bgm_set_volume)(volume, track) };
    done(ruby, status, error_of())
}

/// `bgm_pos(track = nil)`: the position in seconds, as a Float.
fn bgm_pos(ruby: &Ruby, _this: Value, argv: &[Value]) -> Result<Value, Error> {
    let args = binding::scan(ruby, argv, "|o")?;
    let track = track_of(ruby, args.value(0))?;
    let mut pos = 0.0f64;
    let status = unsafe { (engine().bgm_pos)(track, &mut pos) };
    status::check(ruby, status, error_of())?;
    Ok(ruby.float_from_f64(pos).as_value())
}

// --- BGS ----------------------------------------------------------------------

/// `bgs_play(name, volume = 100, pitch = 100, pos = 0.0)`.
fn bgs_play(ruby: &Ruby, _this: Value, argv: &[Value]) -> Result<Value, Error> {
    let args = binding::scan(ruby, argv, "s|iif")?;
    let name = name_of(args.string(0));
    let volume = opt_int(&args, 1, 100);
    let pitch = opt_int(&args, 2, 100);
    let pos = opt_float(&args, 3, 0.0);
    let status = unsafe { (engine().bgs_play)(name.as_ptr(), volume, pitch, pos) };
    done(ruby, status, error_of())
}

/// `bgs_stop`: the arguments are not checked, as in the C++.
fn bgs_stop(ruby: &Ruby, _this: Value, _argv: &[Value]) -> Result<Value, Error> {
    done(ruby, unsafe { (engine().bgs_stop)() }, error_of())
}

/// `bgs_fade(time)`.
fn bgs_fade(ruby: &Ruby, _this: Value, argv: &[Value]) -> Result<Value, Error> {
    let args = binding::scan(ruby, argv, "i")?;
    done(
        ruby,
        unsafe { (engine().bgs_fade)(args.int(0)) },
        error_of(),
    )
}

/// `bgs_pos`: the position in seconds, as a Float (no arguments are read).
fn bgs_pos(ruby: &Ruby, _this: Value, _argv: &[Value]) -> Result<Value, Error> {
    let mut pos = 0.0f64;
    let status = unsafe { (engine().bgs_pos)(&mut pos) };
    status::check(ruby, status, error_of())?;
    Ok(ruby.float_from_f64(pos).as_value())
}

// --- ME and SE ----------------------------------------------------------------

/// `me_play(name, volume = 100, pitch = 100)`.
fn me_play(ruby: &Ruby, _this: Value, argv: &[Value]) -> Result<Value, Error> {
    let args = binding::scan(ruby, argv, "s|ii")?;
    let name = name_of(args.string(0));
    let volume = opt_int(&args, 1, 100);
    let pitch = opt_int(&args, 2, 100);
    done(
        ruby,
        unsafe { (engine().me_play)(name.as_ptr(), volume, pitch) },
        error_of(),
    )
}

/// `me_stop`: the arguments are not checked.
fn me_stop(ruby: &Ruby, _this: Value, _argv: &[Value]) -> Result<Value, Error> {
    done(ruby, unsafe { (engine().me_stop)() }, error_of())
}

/// `me_fade(time)`.
fn me_fade(ruby: &Ruby, _this: Value, argv: &[Value]) -> Result<Value, Error> {
    let args = binding::scan(ruby, argv, "i")?;
    done(ruby, unsafe { (engine().me_fade)(args.int(0)) }, error_of())
}

/// `se_play(name, volume = 100, pitch = 100)`.
fn se_play(ruby: &Ruby, _this: Value, argv: &[Value]) -> Result<Value, Error> {
    let args = binding::scan(ruby, argv, "s|ii")?;
    let name = name_of(args.string(0));
    let volume = opt_int(&args, 1, 100);
    let pitch = opt_int(&args, 2, 100);
    done(
        ruby,
        unsafe { (engine().se_play)(name.as_ptr(), volume, pitch) },
        error_of(),
    )
}

/// `se_stop`: the arguments are not checked.
fn se_stop(ruby: &Ruby, _this: Value, _argv: &[Value]) -> Result<Value, Error> {
    done(ruby, unsafe { (engine().se_stop)() }, error_of())
}

// --- The rest -----------------------------------------------------------------

/// `setup_midi`: the host loads its own SoundFont; nothing to do.
fn setup_midi(ruby: &Ruby, _this: Value, _argv: &[Value]) -> Result<Value, Error> {
    done(ruby, unsafe { (engine().setup_midi)() }, error_of())
}

/// `__reset__`: stops everything (F12 reset, game exit).
fn reset(ruby: &Ruby, _this: Value, _argv: &[Value]) -> Result<Value, Error> {
    done(ruby, unsafe { (engine().reset)() }, error_of())
}

/// Defines the `Audio` module with its functions, in the order the C++ did.
pub fn define(ruby: &Ruby) -> Result<(), Error> {
    let module = ruby.define_module("Audio")?;
    module.define_module_function("bgm_play", method!(bgm_play, -1))?;
    module.define_module_function("bgm_stop", method!(bgm_stop, -1))?;
    module.define_module_function("bgm_fade", method!(bgm_fade, -1))?;
    module.define_module_function("bgm_volume", method!(bgm_volume, -1))?;
    module.define_module_function("bgm_set_volume", method!(bgm_set_volume, -1))?;
    module.define_module_function("bgs_play", method!(bgs_play, -1))?;
    module.define_module_function("bgs_stop", method!(bgs_stop, -1))?;
    module.define_module_function("bgs_fade", method!(bgs_fade, -1))?;
    module.define_module_function("me_play", method!(me_play, -1))?;
    module.define_module_function("me_stop", method!(me_stop, -1))?;
    module.define_module_function("me_fade", method!(me_fade, -1))?;
    module.define_module_function("bgm_pos", method!(bgm_pos, -1))?;
    module.define_module_function("bgs_pos", method!(bgs_pos, -1))?;
    module.define_module_function("setup_midi", method!(setup_midi, -1))?;
    module.define_module_function("se_play", method!(se_play, -1))?;
    module.define_module_function("se_stop", method!(se_stop, -1))?;
    module.define_module_function("__reset__", method!(reset, -1))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_table_has_the_headers_layout() {
        let word = std::mem::size_of::<usize>();
        // 18 function pointers, one per field of MkxpzEngineAudio.
        assert_eq!(std::mem::size_of::<EngineAudio>(), 18 * word);
    }

    #[test]
    fn every_track_is_minus_127() {
        assert_eq!(EVERY_TRACK, -127);
    }
}
