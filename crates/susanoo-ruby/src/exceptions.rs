//! The engine's exception classes: `RbData`'s class table, defined by Rust.
//!
//! `binding-util.h`'s `RbData` used to define these while `mriBindingExecute`
//! built it — `MKXPError`, `PHYSFSError`, `SDLError`, `RGSSError`,
//! `Reset`/`RGSSReset`, `Errno::ENOENT` and the standard classes the engine
//! raises as `Exception::Type` — and `raiseRbExc` raised them with
//! `rb_exc_raise`. Both are Rust's now:
//!
//! - [`define`] makes the classes, at the same point of the engine's bootstrap
//!   (`MkxpzHostRuby::runVm`'s first step, where the `RbData` constructor ran),
//!   so everything defined later finds them;
//! - [`engine_type_class`] maps the engine's own `Exception::Type`
//!   (`util/exception.h`) to the class, which is what `excToRbExc` did;
//! - [`class`] answers a class by its `RbException` index, which is what
//!   `getRbData()->exc[...]` and `raiseRbExc` did.
//!
//! The C++ no longer raises: a call that failed leaves the engine's
//! `Exception::Type` and the message in a `MkxpzRubyFailure`, and Rust raises
//! here. Nothing longjmps through a Rust frame.
//!
//! The names and the hierarchy are the C++'s, byte for byte (the rbsurface
//! baseline is the referee): `MKXPError`, `PHYSFSError` and `SDLError` derive
//! from `Exception`; `RGSSError` from `StandardError`; `Reset` — `RGSSReset`
//! from RGSS3 on — from `Exception`; `Errno::ENOENT` is Ruby's own.

use std::sync::OnceLock;

use magnus::rb_sys::{AsRawValue, FromRawValue};
use magnus::{Error, Module, RClass, RModule, Ruby, Value};
use rb_sys::VALUE;

/// `RbException` (`binding-util.h`): the indices the engine's failures and the
/// `MKXPZ_RUBY_EXC_*` numbers speak. The order is the C++ enum's.
pub const RGSS: i32 = 0;
pub const RESET: i32 = 1;
pub const PHYSFS: i32 = 2;
/// The host's refusal, which Ruby sees as `SDLError`.
pub const HOST: i32 = 3;
pub const MKXP: i32 = 4;
pub const NO_FILE: i32 = 5;
pub const IO: i32 = 6;
pub const TYPE: i32 = 7;
pub const ARGUMENT: i32 = 8;
pub const SYSTEM_EXIT: i32 = 9;
pub const RUNTIME: i32 = 10;
/// `RbExceptionsMax`.
pub const COUNT: usize = 11;

/// `Exception::Type` (`util/exception.h`): what an engine `Exception` carries,
/// and what a `MkxpzRubyFailure` names.
pub const ENGINE_RGSS_ERROR: i32 = 0;
pub const ENGINE_RESET: i32 = 1;
pub const ENGINE_NO_FILE_ERROR: i32 = 2;
pub const ENGINE_IO_ERROR: i32 = 3;
pub const ENGINE_TYPE_ERROR: i32 = 4;
pub const ENGINE_ARGUMENT_ERROR: i32 = 5;
pub const ENGINE_SYSTEM_EXIT: i32 = 6;
pub const ENGINE_RUNTIME_ERROR: i32 = 7;
pub const ENGINE_PHYSFS_ERROR: i32 = 8;
pub const ENGINE_HOST_ERROR: i32 = 9;
pub const ENGINE_MKXP_ERROR: i32 = 10;

/// `excToRbExc` (the array `binding-util.cpp` kept): the `RbException` index an engine
/// `Exception::Type` becomes. A type this build does not know is a
/// `RuntimeError`, as an out-of-range index would have been a read past the
/// array.
pub fn index_of_engine_type(engine_type: i32) -> i32 {
    match engine_type {
        ENGINE_RGSS_ERROR => RGSS,
        ENGINE_RESET => RESET,
        ENGINE_NO_FILE_ERROR => NO_FILE,
        ENGINE_IO_ERROR => IO,
        ENGINE_TYPE_ERROR => TYPE,
        ENGINE_ARGUMENT_ERROR => ARGUMENT,
        ENGINE_SYSTEM_EXIT => SYSTEM_EXIT,
        ENGINE_RUNTIME_ERROR => RUNTIME,
        ENGINE_PHYSFS_ERROR => PHYSFS,
        ENGINE_HOST_ERROR => HOST,
        ENGINE_MKXP_ERROR => MKXP,
        _ => RUNTIME,
    }
}

/// The classes, by `RbException` index. Written once, before anything can
/// raise, and read-only afterwards.
static CLASSES: OnceLock<[VALUE; COUNT]> = OnceLock::new();

/// `RbData::RbData`: defines the engine's exception classes, once. The engine
/// calls this (`defineExceptions`) where it used to build its `RbData`, before
/// its own bindings; [`crate::define`] calls it too, so a VM that only went
/// through it — a test's — gets the classes as well.
///
/// `rgss_version` names `Reset`, which RGSS3 renamed to `RGSSReset`; it is the
/// argument and not an engine call because the first caller may not have the
/// engine's table installed yet.
pub fn define(ruby: &Ruby, rgss_version: i32) -> Result<(), Error> {
    if CLASSES.get().is_some() {
        return Ok(());
    }
    let exception = class_of(unsafe { rb_sys::rb_eException }, ruby);
    let standard_error = class_of(unsafe { rb_sys::rb_eStandardError }, ruby);

    let mut classes = [nil(); COUNT];
    classes[MKXP as usize] = define_class(ruby, "MKXPError", exception)?.as_raw();
    classes[PHYSFS as usize] = define_class(ruby, "PHYSFSError", exception)?.as_raw();
    classes[HOST as usize] = define_class(ruby, "SDLError", exception)?.as_raw();
    classes[RGSS as usize] = define_class(ruby, "RGSSError", standard_error)?.as_raw();
    // RGSS3 renamed it, and a game's scripts see the name of their own version.
    let reset = if rgss_version >= 3 {
        "RGSSReset"
    } else {
        "Reset"
    };
    classes[RESET as usize] = define_class(ruby, reset, exception)?.as_raw();

    classes[NO_FILE as usize] = errno_enoent(ruby)?.as_raw();
    classes[IO as usize] = unsafe { rb_sys::rb_eIOError };
    classes[TYPE as usize] = unsafe { rb_sys::rb_eTypeError };
    classes[ARGUMENT as usize] = unsafe { rb_sys::rb_eArgError };
    classes[SYSTEM_EXIT as usize] = unsafe { rb_sys::rb_eSystemExit };
    classes[RUNTIME as usize] = unsafe { rb_sys::rb_eRuntimeError };

    // A second definition (two bootstraps in one process, a test that defines
    // them itself) keeps the first: the classes are the same objects.
    let _ = CLASSES.set(classes);
    Ok(())
}

/// The class of an `RbException` index, or `nil` before [`define`] — a caller
/// raises through [`class`] instead.
pub fn raw(index: i32) -> VALUE {
    match CLASSES.get() {
        Some(classes) => classes.get(index as usize).copied().unwrap_or_else(nil),
        None => nil(),
    }
}

/// The Ruby exception class of an `RbException` index, with `RuntimeError` for
/// one this build does not know (`raiseRbExc` read past its array instead).
pub fn class(ruby: &Ruby, index: i32) -> magnus::ExceptionClass {
    magnus::ExceptionClass::from_value(unsafe { Value::from_raw(raw(index)) })
        .unwrap_or_else(|| ruby.exception_runtime_error())
}

/// The class the engine's `Exception::Type` becomes: `RGSSError`, `Reset`,
/// `Errno::ENOENT`, `PHYSFSError`, ... — what `raiseRbExc(excToRbExc[type])`
/// raised.
pub fn engine_type_class(ruby: &Ruby, engine_type: i32) -> magnus::ExceptionClass {
    class(ruby, index_of_engine_type(engine_type))
}

/// A Ruby value's class as an `RClass` (the superclass [`define_class`] takes).
fn class_of(value: VALUE, ruby: &Ruby) -> RClass {
    let value = unsafe { Value::from_raw(value) };
    RClass::from_value(value).unwrap_or_else(|| ruby.class_object())
}

/// `rb_define_class(name, superclass)`: a top-level class.
fn define_class(ruby: &Ruby, name: &str, superclass: RClass) -> Result<RClass, Error> {
    ruby.define_class(name, superclass)
}

/// `rb_const_get(rb_const_get(rb_cObject, rb_intern("Errno")), rb_intern("ENOENT"))`:
/// the one engine error whose class is Ruby's own.
fn errno_enoent(ruby: &Ruby) -> Result<Value, Error> {
    let errno: RModule = ruby.class_object().const_get("Errno")?;
    errno.const_get("ENOENT")
}

/// `Qnil`.
fn nil() -> VALUE {
    rb_sys::ruby_special_consts::RUBY_Qnil as VALUE
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine;

    /// `RbException` is the C++ enum's order; the numbers are the ABI's.
    #[test]
    fn the_indices_are_the_cpp_enums() {
        assert_eq!((RGSS, RESET, PHYSFS, HOST, MKXP), (0, 1, 2, 3, 4));
        assert_eq!((NO_FILE, IO, TYPE, ARGUMENT), (5, 6, 7, 8));
        assert_eq!((SYSTEM_EXIT, RUNTIME), (9, 10));
        assert_eq!(COUNT, 11);
        // MKXPZ_RUBY_*: the kinds the engine's valueDataType answers for.
        assert_eq!(engine::FONT, 4);
        assert_eq!(engine::BITMAP, 5);
    }

    /// `excToRbExc`, entry for entry.
    #[test]
    fn every_engine_type_becomes_its_class() {
        let table = [
            (ENGINE_RGSS_ERROR, RGSS),
            (ENGINE_RESET, RESET),
            (ENGINE_NO_FILE_ERROR, NO_FILE),
            (ENGINE_IO_ERROR, IO),
            (ENGINE_TYPE_ERROR, TYPE),
            (ENGINE_ARGUMENT_ERROR, ARGUMENT),
            (ENGINE_SYSTEM_EXIT, SYSTEM_EXIT),
            (ENGINE_RUNTIME_ERROR, RUNTIME),
            (ENGINE_PHYSFS_ERROR, PHYSFS),
            (ENGINE_HOST_ERROR, HOST),
            (ENGINE_MKXP_ERROR, MKXP),
        ];
        for (engine_type, index) in table {
            assert_eq!(index_of_engine_type(engine_type), index);
        }
        // The engine's enum has exactly these eleven members.
        let count = ENGINE_MKXP_ERROR + 1;
        assert_eq!(count as usize, 11);
        for engine_type in 0..count {
            let index = index_of_engine_type(engine_type);
            assert!((0..COUNT as i32).contains(&index), "{engine_type}");
        }
        // Anything else is the class the C++ used for a failed read: RuntimeError.
        assert_eq!(index_of_engine_type(count), RUNTIME);
        assert_eq!(index_of_engine_type(-1), RUNTIME);
    }

    /// Before `define` nothing is there; a class asked for anyway is nil and
    /// Ruby's `RuntimeError` stands in.
    #[test]
    fn undefined_classes_are_nil() {
        assert_eq!(raw(RGSS), rb_sys::ruby_special_consts::RUBY_Qnil as VALUE);
        assert_eq!(raw(-1), rb_sys::ruby_special_consts::RUBY_Qnil as VALUE);
    }
}
