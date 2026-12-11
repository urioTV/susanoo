//! The Ruby glue every class written in Rust needs, with the semantics of the
//! C++ it replaces in `runtime/mkxp-z/binding/`:
//!
//! - [`Args`] parses a method's arguments the way `rb_get_args` (binding-util.cpp)
//!   does: the same messages (`ArgumentError: wrong number of arguments`,
//!   `TypeError: Argument N: Expected float`, ...), the same coercions
//!   (`rb_float_arg`, `rb_int_arg`, `rb_bool_arg`), optional arguments that keep
//!   their default. Extra arguments are accepted and ignored, as the measured
//!   C++ build did (see `EXTRA_ARGUMENTS_ACCEPTED`).
//! - [`arity`] is `rb_check_argc` / `rb_error_arity`.
//! - [`Disposable`] is the `dispose` / `disposed?` pair of disposable-binding.h,
//!   and [`check_disposed`] is its `checkDisposed` (`RGSSError: disposed <name>`).
//! - [`raise`] is `raiseRbExc`: an exception of the engine's class, with its message.
//! - [`protect_raw`] runs a raw `rb-sys` call that may raise, so the exception
//!   comes back as a Rust error and never unwinds through Rust frames.
//!
//! The pure parts (the argument-count rule, the default rule, the type rules)
//! are plain functions with unit tests. The rest needs a VM and is covered by
//! `tests/vm.rs`.

use std::fmt::Write as _;

/// The failure of an argument check, before it becomes a Ruby exception.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ArgError {
    /// `ArgumentError` from `rb_get_args`: `wrong number of arguments`, with
    /// no detail.
    WrongNumber {
        given: usize,
        min: usize,
        max: usize,
    },
    /// `ArgumentError` from `rb_check_argc`: `wrong number of arguments
    /// (given N, expected M)`.
    WrongExact { given: usize, expected: usize },
    /// `ArgumentError` from `rb_error_arity` with a range: `wrong number of
    /// arguments (given N, expected MIN..MAX)`.
    WrongRange {
        given: usize,
        min: usize,
        max: usize,
    },
    /// `TypeError`, `Argument N: Expected <what>` (rb_get_args).
    WrongType {
        position: usize,
        expected: &'static str,
    },
}

impl ArgError {
    /// The Ruby exception class name for this failure.
    pub fn class(&self) -> &'static str {
        match self {
            ArgError::WrongNumber { .. }
            | ArgError::WrongExact { .. }
            | ArgError::WrongRange { .. } => "ArgumentError",
            ArgError::WrongType { .. } => "TypeError",
        }
    }

    /// The message, exactly as the C++ raises it.
    pub fn message(&self) -> String {
        match self {
            ArgError::WrongNumber { .. } => "wrong number of arguments".to_string(),
            ArgError::WrongExact { given, expected } => {
                format!("wrong number of arguments (given {given}, expected {expected})")
            }
            ArgError::WrongRange { given, min, max } => {
                format!("wrong number of arguments (given {given}, expected {min}..{max})")
            }
            ArgError::WrongType { position, expected } => {
                format!("Argument {position}: Expected {expected}")
            }
        }
    }
}

/// `rb_check_argc(actual, expected)`: exactly `expected` arguments.
/// The message is `wrong number of arguments (given N, expected M)`.
pub fn arity(given: usize, expected: usize) -> Result<(), ArgError> {
    if given == expected {
        Ok(())
    } else {
        Err(ArgError::WrongExact { given, expected })
    }
}

/// `rb_error_arity(argc, min, max)`: between `min` and `max` arguments.
pub fn arity_range(given: usize, min: usize, max: usize) -> Result<(), ArgError> {
    if given >= min && given <= max {
        Ok(())
    } else {
        Err(ArgError::WrongRange { given, min, max })
    }
}

/// The count rule of `rb_get_args`: `required` arguments must be present, at
/// most `required + optional` may be given. Only the first failing rule is
/// reported, as the C++ does (missing required first, then extra arguments).
pub fn count(given: usize, required: usize, optional: usize) -> Result<(), ArgError> {
    if given < required || given > required + optional {
        Err(ArgError::WrongNumber {
            given,
            min: required,
            max: required + optional,
        })
    } else {
        Ok(())
    }
}

/// `rb_float_arg`: a Float or a Fixnum becomes an f64; anything else is
/// `Expected float`. `position` is zero-based, as the C++ passes it.
pub fn float_arg(kind: Kind, position: usize) -> Result<Coerce, ArgError> {
    match kind {
        Kind::Float | Kind::Fixnum => Ok(Coerce::Float),
        _ => Err(ArgError::WrongType {
            position,
            expected: "float",
        }),
    }
}

/// `rb_int_arg`: a Float is truncated (NUM2LONG), a Fixnum is taken as it is,
/// anything else is `Expected fixnum`.
pub fn int_arg(kind: Kind, position: usize) -> Result<Coerce, ArgError> {
    match kind {
        Kind::Float => Ok(Coerce::TruncatedFloat),
        Kind::Fixnum => Ok(Coerce::Fixnum),
        _ => Err(ArgError::WrongType {
            position,
            expected: "fixnum",
        }),
    }
}

/// `rb_bool_arg`: true and false are taken, nil is false, anything else is
/// `Expected bool`.
pub fn bool_arg(kind: Kind, position: usize) -> Result<bool, ArgError> {
    match kind {
        Kind::True => Ok(true),
        Kind::False | Kind::Nil => Ok(false),
        _ => Err(ArgError::WrongType {
            position,
            expected: "bool",
        }),
    }
}

/// The Ruby type of an argument, as the C++ coercions look at it
/// (`rb_type`: T_FLOAT, T_FIXNUM, T_TRUE, ...).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Float,
    Fixnum,
    True,
    False,
    Nil,
    String,
    Symbol,
    Other,
}

/// How a numeric argument is read once its kind is known.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Coerce {
    Float,
    Fixnum,
    TruncatedFloat,
}

/// `rb_get_args`'s "Expected string" check, for `s`, `S` and `z`.
pub fn string_arg(kind: Kind, position: usize) -> Result<(), ArgError> {
    match kind {
        Kind::String => Ok(()),
        _ => Err(ArgError::WrongType {
            position,
            expected: "string",
        }),
    }
}

/// `rb_get_args`'s "Expected symbol" check, for `n`.
pub fn symbol_arg(kind: Kind, position: usize) -> Result<(), ArgError> {
    match kind {
        Kind::Symbol => Ok(()),
        _ => Err(ArgError::WrongType {
            position,
            expected: "symbol",
        }),
    }
}

/// `RGSSError`'s `disposed <name>` text (`raiseDisposedAccess`): the class name
/// with its first letter lowercased, as the C++ does with `tolower`.
pub fn disposed_message(class_name: &str) -> String {
    let mut out = String::from("disposed ");
    let mut chars = class_name.chars();
    if let Some(first) = chars.next() {
        out.extend(first.to_lowercase());
    }
    out.push_str(chars.as_str());
    out
}

/// The `dispose` / `disposed?` pair of disposable-binding.h. Implemented by the
/// engine object's Rust side; `None` means the object's data is gone already
/// (the C++ `getPrivateDataNoRaise` returned NULL).
pub trait Disposable {
    /// Whether the object is disposed (`isDisposed`).
    fn is_disposed(&self) -> bool;
    /// Dispose it (`dispose`).
    fn dispose(&mut self);
}

/// `disposableIsDisposed`: a missing object counts as disposed.
pub fn disposed<T: Disposable>(object: Option<&T>) -> bool {
    match object {
        Some(object) => object.is_disposed(),
        None => true,
    }
}

/// `checkDisposed`: the error a method on a disposed object raises, or `Ok`.
/// `class_name` is the Ruby class's name, as `raiseDisposedAccess` reports it.
pub fn check_disposed<T: Disposable>(object: Option<&T>, class_name: &str) -> Result<(), String> {
    if disposed(object) {
        Err(disposed_message(class_name))
    } else {
        Ok(())
    }
}

/// Renders a Ruby-style `%f` (six decimals) as `sprintf` does, including
/// the non-finite spellings `Inf` and `NaN` that the C library prints.
pub fn format_float(value: f64) -> String {
    if value.is_nan() {
        "NaN".to_string()
    } else if value.is_infinite() {
        if value < 0.0 {
            "-Inf".to_string()
        } else {
            "Inf".to_string()
        }
    } else {
        let mut out = String::new();
        let _ = write!(out, "{value:.6}");
        out
    }
}

// --- Ruby-facing: the values, the object and the calls ------------------------

/// Extra arguments beyond the format are accepted and ignored. This is what the
/// measured C++ build did: the surface baseline (tests/rbsurface/baseline.txt)
/// has `Color.new(1,2,3,4,5)`, `Tone.new(1,2,3,4,5)` and `Rect.new(1,2,3,4,5)`
/// returning their objects. The `rb_get_args` source check that would refuse
/// them is under `#ifndef NDEBUG`, and it does not account for that result, so
/// the rule is taken from the measurement, not from the source.
const EXTRA_ARGUMENTS_ACCEPTED: bool = true;

/// `ArgError` as the Ruby exception it raises: `ArgumentError` or `TypeError`.
pub fn arg_error_to_ruby(ruby: &Ruby, error: &ArgError) -> Error {
    let class = match error {
        ArgError::WrongNumber { .. }
        | ArgError::WrongExact { .. }
        | ArgError::WrongRange { .. } => ruby.exception_arg_error(),
        ArgError::WrongType { .. } => ruby.exception_type_error(),
    };
    Error::new(class, error.message())
}

/// Runs a raw `rb-sys` call that may raise. Ruby's longjmp is caught by magnus
/// and returned as an error, so no Rust frame is unwound by it.
pub fn protect_raw<F>(func: F) -> Result<Value, Error>
where
    F: FnOnce() -> VALUE,
{
    magnus::rb_sys::protect(func).map(|raw| unsafe { <Value as FromRawValue>::from_raw(raw) })
}

use magnus::rb_sys::{AsRawValue, FromRawValue};
use magnus::{Error, Float, RClass, RString, Ruby, Symbol, Value};
use rb_sys::VALUE;
use std::ffi::{CStr, c_void};

use crate::engine::{self, Kind as ObjectKind};
use crate::exceptions;
use crate::typed;
use crate::values::{self, Handle};

/// A Ruby value's kind, as the coercions above need it.
fn kind_of(value: Value) -> Kind {
    let raw = value.as_raw();
    if raw & 1 == 1 {
        return Kind::Fixnum;
    }
    if raw == rb_sys::ruby_special_consts::RUBY_Qtrue as VALUE {
        return Kind::True;
    }
    if raw == rb_sys::ruby_special_consts::RUBY_Qfalse as VALUE {
        return Kind::False;
    }
    if raw == rb_sys::ruby_special_consts::RUBY_Qnil as VALUE {
        return Kind::Nil;
    }
    if Float::from_value(value).is_some() {
        Kind::Float
    } else if RString::from_value(value).is_some() {
        Kind::String
    } else if Symbol::from_value(value).is_some() {
        Kind::Symbol
    } else {
        Kind::Other
    }
}

/// The value of a Fixnum (`FIX2LONG`): its tagged word shifted right.
fn fixnum_value(value: Value) -> i64 {
    // Sign-extend the tagged word at VALUE's width before widening. On wasm32
    // a negative Fixnum stored in VALUE would otherwise widen as positive.
    ((value.as_raw() as isize) >> 1) as i64
}

/// `NUM2LONG` for a Float, with Ruby's own range errors.
fn num2long(value: Value) -> Result<i64, Error> {
    let raw = value.as_raw();
    let n = protect_raw(|| unsafe { rb_sys::rb_num2long(raw) as VALUE })?;
    Ok(n.as_raw() as isize as i64)
}

/// One argument after its format letter has been applied.
#[derive(Clone, Copy)]
pub enum Arg {
    /// `f`: the Float or Fixnum as a double.
    Float(f64),
    /// `i`: the number as a C `int` (a Float truncated first).
    Int(i32),
    /// `b`: a Ruby boolean's value.
    Bool(bool),
    /// `o` and `n`: the value itself.
    Value(Value),
    /// `s` and `S`: the string.
    Str(RString),
}

/// The arguments of one call, as `rb_get_args` leaves them: one entry for each
/// format letter that was given an argument, in order.
pub struct Args {
    /// The arguments, inline: a bound method's format is a handful, and one heap allocation per call is a real cost in
    /// the scene's per-frame loops (a tilemap sets thousands of properties a frame).
    values: [Arg; MAX_ARGS],
    len: usize,
}

/// The most arguments one format may name (the widest here is `ffifffii`).
const MAX_ARGS: usize = 12;

impl Args {
    fn from_format_len(len: usize) -> Self {
        assert!(
            len <= MAX_ARGS,
            "argument format names {len} arguments, more than {MAX_ARGS}"
        );
        Args {
            values: [Arg::Bool(false); MAX_ARGS],
            len: 0,
        }
    }

    /// How many arguments were scanned.
    pub fn len(&self) -> usize {
        self.len
    }

    /// Whether no argument was scanned.
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// The arguments scanned, in the format's order.
    pub fn values(&self) -> &[Arg] {
        &self.values[..self.len]
    }

    /// Argument `i` as a double (an `f`). Out of range is 0: the format fixes
    /// how many arguments a method reads, so callers only ask for those.
    pub fn float(&self, i: usize) -> f64 {
        match self.values().get(i) {
            Some(Arg::Float(f)) => *f,
            _ => 0.0,
        }
    }

    /// Argument `i` as a double, or `default` when it was not given (`|`).
    pub fn float_or(&self, i: usize, default: f64) -> f64 {
        match self.values().get(i) {
            Some(Arg::Float(f)) => *f,
            _ => default,
        }
    }

    /// Argument `i` as a C int (an `i`), or `default` when it was not given.
    pub fn int_or(&self, i: usize, default: i32) -> i32 {
        match self.values().get(i) {
            Some(Arg::Int(n)) => *n,
            _ => default,
        }
    }

    /// Argument `i` as a C int (an `i`).
    pub fn int(&self, i: usize) -> i32 {
        match self.values().get(i) {
            Some(Arg::Int(n)) => *n,
            _ => 0,
        }
    }

    /// Argument `i` as a value (an `o` or `n`).
    pub fn value(&self, i: usize) -> Option<Value> {
        match self.values().get(i) {
            Some(Arg::Value(v)) => Some(*v),
            _ => None,
        }
    }

    /// Argument `i` as a string (an `s` or `S`).
    pub fn string(&self, i: usize) -> Option<RString> {
        match self.values().get(i) {
            Some(Arg::Str(s)) => Some(*s),
            _ => None,
        }
    }
}

/// `rb_get_args(argc, argv, format)`. The format letters are those the C++
/// implements: `f`, `i`, `b`, `o`, `s`, `S`, `n`, and `|` before the optional
/// ones. The checks run in the C++ order: for each letter, the count first,
/// then the coercion of that argument.
pub fn scan(ruby: &Ruby, argv: &[Value], format: &str) -> Result<Args, Error> {
    let format_len = format.chars().filter(|c| *c != '|').count();
    let mut args = Args::from_format_len(format_len);
    let mut optional = false;
    let mut index = 0usize;
    for spec in format.chars() {
        if spec == '|' {
            optional = true;
            if index >= argv.len() {
                break;
            }
            continue;
        }
        if index >= argv.len() {
            if !optional {
                return Err(arg_error(
                    ruby,
                    ArgError::WrongNumber {
                        given: argv.len(),
                        min: format_required(format),
                        max: format_required(format) + format_optional(format),
                    },
                ));
            }
            break;
        }
        let value = argv[index];
        let arg = match spec {
            'f' => match float_arg(kind_of(value), index) {
                Ok(_) => Arg::Float(match kind_of(value) {
                    Kind::Fixnum => fixnum_value(value) as i32 as f64,
                    _ => Float::from_value(value).map_or(0.0, |f| f.to_f64()),
                }),
                Err(error) => return Err(arg_error(ruby, error)),
            },
            'i' => match int_arg(kind_of(value), index) {
                Ok(Coerce::TruncatedFloat) => Arg::Int(num2long(value)? as i32),
                Ok(_) => Arg::Int(fixnum_value(value) as i32),
                Err(error) => return Err(arg_error(ruby, error)),
            },
            'b' => match bool_arg(kind_of(value), index) {
                Ok(b) => Arg::Bool(b),
                Err(error) => return Err(arg_error(ruby, error)),
            },
            'o' => Arg::Value(value),
            's' | 'S' => match string_arg(kind_of(value), index) {
                Ok(()) => {
                    Arg::Str(RString::from_value(value).unwrap_or_else(|| ruby.str_from_slice(b"")))
                }
                Err(error) => return Err(arg_error(ruby, error)),
            },
            'n' => match symbol_arg(kind_of(value), index) {
                Ok(()) => Arg::Value(value),
                Err(error) => return Err(arg_error(ruby, error)),
            },
            other => panic!("invalid argument specifier {other}"),
        };
        args.values[args.len] = arg;
        args.len += 1;
        index += 1;
    }
    if !EXTRA_ARGUMENTS_ACCEPTED && argv.len() > index {
        return Err(arg_error(
            ruby,
            ArgError::WrongNumber {
                given: argv.len(),
                min: format_required(format),
                max: format_required(format) + format_optional(format),
            },
        ));
    }
    Ok(args)
}

/// The number of required letters in a format (those before `|`).
fn format_required(format: &str) -> usize {
    format.split('|').next().unwrap_or("").chars().count()
}

/// The number of optional letters in a format (those after `|`).
fn format_optional(format: &str) -> usize {
    match format.split_once('|') {
        Some((_, rest)) => rest.chars().count(),
        None => 0,
    }
}

/// The arguments of an `initialize` method, as the C++ `INIT_FUN` reads them:
/// no argument at all means the default constructor (`None`); otherwise the
/// format's arguments, with their defaults.
pub fn init_args(ruby: &Ruby, argv: &[Value], format: &str) -> Result<Option<Args>, Error> {
    if argv.is_empty() {
        Ok(None)
    } else {
        scan(ruby, argv, format).map(Some)
    }
}

/// `ArgError` as the Ruby exception it raises.
pub fn arg_error(ruby: &Ruby, error: ArgError) -> Error {
    arg_error_to_ruby(ruby, &error)
}

/// A raised failure: the class the C++ raised and its message.
pub enum Failure {
    /// `ArgumentError` (the C++ `Exception(ArgumentError, ...)`).
    Argument(String),
    /// `RGSSError` (the C++ `Exception(RGSSError, ...)`).
    Rgss(String),
    /// `MKXPError` (the C++ `Exception(MKXPError, ...)`).
    Mkxp(String),
    /// The host's refusal, `SDLError` (the C++ `Exception(HostError, ...)`).
    Host(String),
}

/// `raiseRbExc`: the exception a [`Failure`] stands for. The classes are
/// [`crate::exceptions`]'s — the ones `RbData` used to hold.
pub fn fail(ruby: &Ruby, failure: Failure) -> Error {
    let (index, message) = match failure {
        Failure::Argument(message) => return Error::new(ruby.exception_arg_error(), message),
        Failure::Rgss(message) => (exceptions::RGSS, message),
        Failure::Mkxp(message) => (exceptions::MKXP, message),
        Failure::Host(message) => (exceptions::HOST, message),
    };
    Error::new(exceptions::class(ruby, index), message)
}

/// `rb_obj_classname`: the name of the value's class.
pub fn class_name(value: Value) -> String {
    let raw = value.as_raw();
    let name = unsafe { CStr::from_ptr(rb_sys::rb_obj_classname(raw)) };
    name.to_string_lossy().into_owned()
}

/// Whether value is an instance of the engine class `kind` (a subclass
/// included), whatever it holds.
pub fn is_kind(value: Value, kind: ObjectKind) -> bool {
    typed::is_kind(value.as_raw(), kind)
}

/// `RTYPEDDATA_DATA`: the raw object `value` holds, or NULL. Nothing may be
/// read through the pointer from safe code; the callers that need to use the
/// object take it as a [`Handle`] instead.
pub fn object_or_none(value: Value, kind: ObjectKind) -> *mut c_void {
    typed::data_of(value.as_raw(), kind)
}

/// The [`Handle`] `value` holds, or `None` when it holds no object.
pub fn handle_or_none(value: Value, kind: ObjectKind) -> Option<Handle> {
    typed::handle_of(value.as_raw(), kind)
}

/// `getPrivateData`: the object value holds; a disposed (missing) one raises
/// `RGSSError: disposed <class>`.
pub fn object(ruby: &Ruby, value: Value, kind: ObjectKind) -> Result<Handle, Error> {
    handle_or_none(value, kind)
        .ok_or_else(|| fail(ruby, Failure::Rgss(disposed_message(kind.name()))))
}

/// `getPrivateDataCheck`: the object of an argument, which must be an instance
/// of `kind` (`TypeError: Can't convert <class> into <kind>`).
pub fn checked_object(ruby: &Ruby, value: Value, kind: ObjectKind) -> Result<Handle, Error> {
    if !is_kind(value, kind) {
        let message = format!("Can't convert {} into {}", class_name(value), kind.name());
        return Err(Error::new(ruby.exception_type_error(), message));
    }
    object(ruby, value, kind)
}

/// The raw form of [`checked_object`], for the engine calls that still take a
/// `void *` (the Bitmap table).
///
/// The pointer is only for an immediate engine call: it carries no liveness
/// promise of its own, so it must not be stored.
pub fn checked_object_raw(
    ruby: &Ruby,
    value: Value,
    kind: ObjectKind,
) -> Result<*mut c_void, Error> {
    let object = checked_object(ruby, value, kind)?;
    // SAFETY: `checked_object` read the handle from a live Ruby value; the
    // pointer is used only where the caller hands it to the engine, which does
    // not keep it past the call.
    Ok(unsafe { object.raw() })
}

/// Gives `value` the object (ownership passes; the one it held is freed), as
/// `setPrivateData` does. `None` empties it.
///
/// # Safety
/// `value` must be an instance of the class `kind` (the allocator's class, or
/// the `rb_obj_alloc` of `_load`), and `object` must be an owned handle nobody
/// else keeps. The object `value` held before is released, so it must never
/// have been handed to the engine: a value object the engine borrows is
/// updated in place instead (`init_copy` does that).
pub unsafe fn adopt(value: Value, kind: ObjectKind, object: Option<Handle>) {
    // SAFETY: the caller's contract.
    unsafe {
        typed::adopt_raw(
            value.as_raw(),
            kind,
            object.map_or(std::ptr::null_mut(), |object| object.raw()),
        )
    };
}

/// `setPrivateData` for an object the engine handed over as a bare pointer
/// (the scene elements' property objects).
///
/// # Safety
/// `owned` must be a live engine object of the class `kind`, owned by nobody:
/// the Ruby object takes it and frees it when collected.
pub unsafe fn adopt_raw_object(value: Value, kind: ObjectKind, owned: *mut c_void) {
    // SAFETY: the caller's contract.
    unsafe { typed::adopt_raw(value.as_raw(), kind, owned) };
}

/// `Serializable::_dump`'s body (serializable-binding.h): the Marshal form of
/// an object, as a binary string. `on_failure` is the exception of a form the
/// engine refuses to write (Table's `MKXPError`).
pub fn dump(ruby: &Ruby, object: Handle, on_failure: Option<Failure>) -> Result<RString, Error> {
    let values = values::get();
    let size = values.marshal_size(object).max(0) as usize;
    let mut bytes = vec![0u8; size];
    let status = values.marshal_write(object, &mut bytes);
    if status != 0 {
        // Only Table can fail here (a table whose values cannot be encoded).
        // For the value classes the host cannot fail either; a missing message
        // is a host fault.
        return Err(match on_failure {
            Some(failure) => fail(ruby, failure),
            None => Error::new(
                ruby.exception_runtime_error(),
                "Marshal: the engine cannot write the form",
            ),
        });
    }
    Ok(ruby.str_from_slice(&bytes))
}

/// `objectLoad` (serializable-binding.h): `_load(data)` on a class. The data
/// is decoded first; `rb_obj_alloc` then makes the instance of the receiver's
/// class, which takes the decoded object. Refused data raises `on_failure`.
pub fn load(
    ruby: &Ruby,
    class: RClass,
    argv: &[Value],
    kind: ObjectKind,
    on_failure: Failure,
) -> Result<Value, Error> {
    let args = scan(ruby, argv, "s")?;
    let source = args.string(0).ok_or_else(|| {
        arg_error(
            ruby,
            ArgError::WrongType {
                position: 0,
                expected: "string",
            },
        )
    })?;
    let bytes = unsafe { source.as_slice() }.to_vec();
    let decoded = values::get()
        .marshal_read(kind, &bytes)
        .ok_or_else(|| fail(ruby, on_failure))?;
    let class_raw = class.as_raw();
    let obj = match protect_raw(|| unsafe { rb_sys::rb_obj_alloc(class_raw) }) {
        Ok(obj) => obj,
        Err(error) => {
            // SAFETY: `decoded` is a fresh object from `marshal_read` that no
            // Ruby object adopted; this is its one release.
            unsafe { values::get().destroy(decoded) };
            return Err(error);
        }
    };
    // SAFETY: `obj` is an instance of `kind`'s class (just allocated from it),
    // and `decoded` is an owned object nobody else keeps. The allocator's
    // default box is the one this replaces; it was never handed to the engine.
    unsafe { adopt(obj, kind, Some(decoded)) };
    Ok(obj)
}

/// `initialize_copy` (INITCOPY_FUN): `rb_obj_init_copy` (which raises for a
/// frozen receiver or a different class), then a copy of the other object.
///
/// The copy goes into the object the receiver already holds when it has one.
/// That object may be attached to a scene element: `Sprite#src_rect`,
/// `Tilemap#map_data` and the like are the same boxes the engine reads every
/// frame, and replacing the typed data would free a box the engine still
/// points at. Copying in place keeps the address; the values are the copy's.
pub fn init_copy(
    ruby: &Ruby,
    this: Value,
    argv: &[Value],
    kind: ObjectKind,
) -> Result<Value, Error> {
    let args = scan(ruby, argv, "o")?;
    let orig = args.value(0).ok_or_else(|| {
        arg_error(
            ruby,
            ArgError::WrongNumber {
                given: argv.len(),
                min: 1,
                max: 1,
            },
        )
    })?;
    let this_raw = this.as_raw();
    let orig_raw = orig.as_raw();
    protect_raw(|| unsafe { rb_sys::rb_obj_init_copy(this_raw, orig_raw) })?;
    let source = object(ruby, orig, kind)?;
    match handle_or_none(this, kind) {
        // A receiver that holds no object yet (its allocator answered NULL):
        // it takes ownership of a fresh copy.
        None => {
            let copy = values::get().copy(source);
            // SAFETY: `this` is of `kind`'s class (rb_obj_init_copy checked it)
            // and holds no object; `copy` is fresh and owned by nobody else.
            unsafe { adopt(this, kind, copy) };
        }
        // A receiver that already holds one (an `Object#allocate`'s default,
        // `dup`'s, or an attached element property): copy the values in, so
        // the address the engine holds stays the same.
        Some(existing) => values::get().assign(existing, source),
    }
    Ok(this)
}

/// A single argument as a double: the `f` coercion, for a method that takes
/// exactly one argument at `position`.
pub fn float_of(ruby: &Ruby, value: Value, position: usize) -> Result<f64, Error> {
    match float_arg(kind_of(value), position) {
        Ok(_) => Ok(match kind_of(value) {
            Kind::Fixnum => fixnum_value(value) as f64,
            _ => Float::from_value(value).map_or(0.0, |f| f.to_f64()),
        }),
        Err(error) => Err(arg_error(ruby, error)),
    }
}

/// A single argument as a C int: the `i` coercion.
pub fn int_of(ruby: &Ruby, value: Value, position: usize) -> Result<i32, Error> {
    match int_arg(kind_of(value), position) {
        Ok(Coerce::TruncatedFloat) => Ok(num2long(value)? as i32),
        Ok(_) => Ok(fixnum_value(value) as i32),
        Err(error) => Err(arg_error(ruby, error)),
    }
}

/// `NUM2INT`: a Ruby value as a C int, with Ruby's own conversion errors.
pub fn num2int(value: Value) -> Result<i32, Error> {
    let raw = value.as_raw();
    // In-range immediate integers cannot raise or call Ruby. In particular,
    // tile lookups do three of these per tile; on WASI each rb_protect would
    // capture and rewind the Asyncify stack even for a plain integer.
    if raw & 1 == 1
        && let Ok(n) = i32::try_from(fixnum_value(value))
    {
        return Ok(n);
    }
    let n = protect_raw(|| unsafe { rb_sys::rb_num2int(raw) as VALUE })?;
    Ok(n.as_raw() as i64 as i32)
}

/// The `Color#set`-style comparison (EQUAL_FUN): a `==` between two objects of
/// one class. From RGSS3 a different class is simply not equal; from RGSS1 and
/// 2 it is a TypeError.
pub fn equal(ruby: &Ruby, this: Value, argv: &[Value], kind: ObjectKind) -> Result<bool, Error> {
    let mine = object(ruby, this, kind)?;
    let args = scan(ruby, argv, "o")?;
    let other = args.value(0).ok_or_else(|| {
        arg_error(
            ruby,
            ArgError::WrongNumber {
                given: argv.len(),
                min: 1,
                max: 1,
            },
        )
    })?;
    if unsafe { (engine::get().rgss_version)() } >= 3 && !is_kind(other, kind) {
        return Ok(false);
    }
    let theirs = checked_object(ruby, other, kind)?;
    Ok(values::get().equal(mine, theirs))
}

/// Argument `i` as a bool, for a method that scans a `b` and has no other way
/// to read it (the `b` coercion itself, and its `Argument N: Expected bool`
/// message, are [`scan`]'s). `false` when the format scanned no such argument.
pub fn argument_bool(args: &Args, i: usize) -> bool {
    matches!(args.values().get(i), Some(Arg::Bool(true)))
}

/// The Ruby kind of a value, for the coercions above (`rb_type`), as the
/// wave-7 classes need it: `Symbol`, `String`, ... (see [`Kind`]).
pub fn value_kind(value: Value) -> Kind {
    kind_of(value)
}

/// The argument at `i` when the call gave it (`Some`), or `None` when it was
/// left out and the default applies.
pub fn given(args: &Args, i: usize) -> Option<Value> {
    args.value(i)
}

/// `rb_obj_classname`-free check for a value's truth as a Ruby boolean argument
/// (`rb_bool_arg`): `true`, `false` and `nil` only.
pub fn bool_value(ruby: &Ruby, value: Value) -> Result<bool, Error> {
    bool_arg(kind_of(value), 0).map_err(|error| arg_error(ruby, error))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_arity_message_matches_check_argc() {
        assert!(arity(2, 2).is_ok());
        let error = arity(1, 2).unwrap_err();
        assert_eq!(error.class(), "ArgumentError");
        assert_eq!(
            error.message(),
            "wrong number of arguments (given 1, expected 2)"
        );
        assert_eq!(error.class(), "ArgumentError");
    }

    #[test]
    fn count_rule_matches_rb_get_args() {
        // Color#initialize: fff|f
        assert!(count(3, 3, 1).is_ok());
        assert!(count(4, 3, 1).is_ok());
        let missing = count(2, 3, 1).unwrap_err();
        assert_eq!(missing.message(), "wrong number of arguments");
        let extra = count(5, 3, 1).unwrap_err();
        assert_eq!(extra.message(), "wrong number of arguments");
        assert_eq!(extra.class(), "ArgumentError");
    }

    #[test]
    fn float_accepts_float_and_fixnum_only() {
        assert_eq!(float_arg(Kind::Float, 0), Ok(Coerce::Float));
        assert_eq!(float_arg(Kind::Fixnum, 2), Ok(Coerce::Float));
        let error = float_arg(Kind::Nil, 1).unwrap_err();
        assert_eq!(error.class(), "TypeError");
        assert_eq!(error.message(), "Argument 1: Expected float");
    }

    #[test]
    fn int_truncates_float_and_refuses_the_rest() {
        assert_eq!(int_arg(Kind::Float, 0), Ok(Coerce::TruncatedFloat));
        assert_eq!(int_arg(Kind::Fixnum, 3), Ok(Coerce::Fixnum));
        let error = int_arg(Kind::String, 0).unwrap_err();
        assert_eq!(error.message(), "Argument 0: Expected fixnum");
    }

    #[test]
    fn bool_takes_nil_as_false() {
        assert_eq!(bool_arg(Kind::True, 0), Ok(true));
        assert_eq!(bool_arg(Kind::False, 0), Ok(false));
        assert_eq!(bool_arg(Kind::Nil, 0), Ok(false));
        let error = bool_arg(Kind::Fixnum, 4).unwrap_err();
        assert_eq!(error.message(), "Argument 4: Expected bool");
    }

    #[test]
    fn string_and_symbol_checks_name_their_type() {
        assert_eq!(
            string_arg(Kind::Symbol, 0).unwrap_err().message(),
            "Argument 0: Expected string"
        );
        assert_eq!(
            symbol_arg(Kind::String, 1).unwrap_err().message(),
            "Argument 1: Expected symbol"
        );
        assert!(string_arg(Kind::String, 0).is_ok());
        assert!(symbol_arg(Kind::Symbol, 0).is_ok());
    }

    #[test]
    fn disposed_message_lowercases_the_first_letter() {
        assert_eq!(disposed_message("Bitmap"), "disposed bitmap");
        assert_eq!(disposed_message("Color"), "disposed color");
        assert_eq!(disposed_message(""), "disposed ");
    }

    struct Thing {
        disposed: bool,
    }

    impl Disposable for Thing {
        fn is_disposed(&self) -> bool {
            self.disposed
        }
        fn dispose(&mut self) {
            self.disposed = true;
        }
    }

    #[test]
    fn a_missing_object_counts_as_disposed() {
        assert!(disposed::<Thing>(None));
        assert!(!disposed(Some(&Thing { disposed: false })));
        assert!(disposed(Some(&Thing { disposed: true })));
    }

    #[test]
    fn check_disposed_raises_only_when_disposed() {
        let mut thing = Thing { disposed: false };
        assert!(check_disposed(Some(&thing), "Table").is_ok());
        thing.dispose();
        assert_eq!(
            check_disposed(Some(&thing), "Table"),
            Err("disposed table".to_string())
        );
        assert_eq!(
            check_disposed::<Thing>(None, "Table"),
            Err("disposed table".to_string())
        );
    }

    #[test]
    fn format_float_matches_c_printf() {
        assert_eq!(format_float(1.0), "1.000000");
        assert_eq!(format_float(-0.5), "-0.500000");
        assert_eq!(format_float(f64::NAN), "NaN");
        assert_eq!(format_float(f64::INFINITY), "Inf");
        assert_eq!(format_float(f64::NEG_INFINITY), "-Inf");
    }
}

/// Argument `i` as a Ruby boolean (a `b`), or `false` when it was not given.
/// Appended for the scene elements, whose bool setters read a `b`.
#[allow(clippy::items_after_test_module)]
pub fn bool_arg_of(args: &Args, i: usize) -> bool {
    matches!(args.values().get(i), Some(Arg::Bool(true)))
}
