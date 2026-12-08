//! `Color`, `Tone` and `Rect`: the methods of `runtime/mkxp-z/binding/
//! etc-binding.cpp`, written in Rust.
//!
//! The objects are the engine's (the old host ABI): a Ruby `Color` holds
//! the engine's `Color`, reached with `binding::object`. Each method calls the
//! engine's method of the same name, so the change notifies and the derived
//! forms are the engine's, exactly as before.
//!
//! Behaviour kept from the C++:
//! - `initialize` with no argument is the default object (`Color` 0,0,0,0;
//!   `Tone` 0,0,0,0; `Rect` 0,0,0,0); with arguments the fourth defaults to
//!   255 (Color), 0 (Tone) and there is no default for Rect (all four required).
//!   On a reinitialise the same object is overwritten, not replaced.
//! - `set` with one argument copies that object; with more it sets the fields.
//! - `==`, `===`, `eql?` compare; from RGSS3 a different class is `false`,
//!   before it is a TypeError.
//! - `to_s` and `inspect` print `(a, b, c, d)` with `%f` (Color, Tone) or `%d`
//!   (Rect).
//! - `Rect#empty` returns the receiver.
//! - Every method is defined with arity -1, as the C++ defines them: getters,
//!   `to_s`, `empty` ignore any arguments they are given.

use magnus::{Error, RClass, Ruby, TryConvert, Value, method, prelude::*};

use crate::binding::{self, Failure};
use crate::engine::Kind;
use crate::values;

/// `method!(f, -1)`, with one difference: a zero-argument call whose `argv` is
/// `NULL` gets a dangling pointer instead of `NULL`.
///
/// Ruby's own VM passes an array even for zero arguments, but its core calls
/// `inspect` and `to_s` through `rb_funcallv(obj, id, 0, NULL)` (`rb_inspect`,
/// `rb_obj_as_string`), and `slice::from_raw_parts` requires a non-null pointer
/// even for a zero length. Without this, building the message of a frozen
/// `Color`/`Tone`/`Rect` (`rb_error_frozen_object` inspects the receiver)
/// aborts the engine. The pointer is never read: the slice is empty.
macro_rules! stringify_method {
    ($name:expr) => {{
        unsafe extern "C" fn anon(
            argc: std::ffi::c_int,
            argv: *const magnus::Value,
            this: magnus::Value,
        ) -> magnus::Value {
            use magnus::method::RubyMethodCAry;
            let argv = if argv.is_null() {
                std::ptr::NonNull::<magnus::Value>::dangling().as_ptr()
            } else {
                argv
            };
            // SAFETY: the C entry point's contract. `argv` is the VM's array of
            // `argc` values; the dangling pointer stands in only for an empty
            // call, where no element is read.
            unsafe { $name.call_handle_error(&magnus::Ruby::get_unchecked(), argc, argv, this) }
        }
        anon as unsafe extern "C" fn(
            std::ffi::c_int,
            *const magnus::Value,
            magnus::Value,
        ) -> magnus::Value
    }};
}

/// `_rb_define_method(klass, name, Klass##Get##Attr)` for the value methods.
/// The C++ returns `rb_float_new` or `rb_fix_new` for the getter.
fn get_float(ruby: &Ruby, this: Value, kind: Kind, index: i32) -> Result<f64, Error> {
    let object = binding::object(ruby, this, kind)?;
    Ok(values::get().channel(object, index))
}

fn get_int(ruby: &Ruby, this: Value, kind: Kind, index: i32) -> Result<i64, Error> {
    let object = binding::object(ruby, this, kind)?;
    Ok(values::get().channel(object, index) as i64)
}

/// `ATTR_RW`'s setter: one argument, coerced as the C++ does (`f` for doubles,
/// `i` for ints) by scanning the arguments; returns the argument as given. The
/// method is defined with arity -1, as the C++ defines it, so the scan decides.
fn set_float(
    ruby: &Ruby,
    this: Value,
    argv: &[Value],
    kind: Kind,
    index: i32,
) -> Result<Value, Error> {
    let object = binding::object(ruby, this, kind)?;
    let args = binding::scan(ruby, argv, "f")?;
    values::get().set_channel(object, index, args.float(0));
    Ok(argv[0])
}

fn set_int(
    ruby: &Ruby,
    this: Value,
    argv: &[Value],
    kind: Kind,
    index: i32,
) -> Result<Value, Error> {
    let object = binding::object(ruby, this, kind)?;
    let args = binding::scan(ruby, argv, "i")?;
    values::get().set_channel(object, index, args.int(0) as f64);
    Ok(argv[0])
}

/// The defaults of `INIT_FUN`: the fourth argument of a Color or Tone is
/// optional; a Rect takes exactly four.
/// The four values of an `INIT_FUN` / `SET_FUN` call, as doubles. Rect's
/// format is `iiii`, so its values are the ints `i` produced (truncated, as
/// `NUM2LONG` does): read them as ints, never as the double default.
fn values_of(args: &binding::Args, format: &str, defaults: [f64; 4]) -> [f64; 4] {
    let mut values = [0.0; 4];
    for (i, slot) in values.iter_mut().enumerate() {
        *slot = if format.starts_with('i') {
            args.int_or(i, defaults[i] as i32) as f64
        } else {
            args.float_or(i, defaults[i])
        };
    }
    values
}

fn initialize(
    ruby: &Ruby,
    this: Value,
    argv: &[Value],
    kind: Kind,
    format: &str,
    defaults: [f64; 4],
) -> Result<Value, Error> {
    let given =
        binding::init_args(ruby, argv, format)?.map(|args| values_of(&args, format, defaults));
    let made = values::get().make(kind, given);
    match binding::handle_or_none(this, kind) {
        // SAFETY: `this` is of the class `kind` (the method's receiver), and
        // the object it holds, if any, is the allocator's default — never
        // handed to the engine, which only borrows objects from a scene
        // element after `initialize_copy`/`initialize` have run.
        None => unsafe { binding::adopt(this, kind, made) },
        Some(existing) => {
            if let Some(made) = made {
                values::get().assign(existing, made);
                // SAFETY: `made` is the fresh object this method made and has
                // not adopted; this is its one release.
                unsafe { values::get().destroy(made) };
            }
        }
    }
    Ok(this)
}

fn set_all(
    ruby: &Ruby,
    this: Value,
    argv: &[Value],
    kind: Kind,
    format: &str,
    defaults: [f64; 4],
) -> Result<Value, Error> {
    let object = binding::object(ruby, this, kind)?;
    if argv.len() == 1 {
        let other = binding::checked_object(ruby, argv[0], kind)?;
        values::get().assign(object, other);
        return Ok(this);
    }
    let args = binding::scan(ruby, argv, format)?;
    let values = values_of(&args, format, defaults);
    values::get().set_all(object, values);
    Ok(this)
}

fn equal(ruby: &Ruby, this: Value, argv: &[Value], kind: Kind) -> Result<bool, Error> {
    binding::equal(ruby, this, argv, kind)
}

/// `to_s`/`inspect`: `(a, b, c, d)` with `%f`, or `%d` for a Rect.
fn stringify(ruby: &Ruby, this: Value, kind: Kind) -> Result<String, Error> {
    let object = binding::object(ruby, this, kind)?;
    let read = |index| values::get().channel(object, index);
    let text = match kind {
        Kind::Rect => format!(
            "({}, {}, {}, {})",
            read(0) as i64,
            read(1) as i64,
            read(2) as i64,
            read(3) as i64
        ),
        _ => format!(
            "({}, {}, {}, {})",
            binding::format_float(read(0)),
            binding::format_float(read(1)),
            binding::format_float(read(2)),
            binding::format_float(read(3))
        ),
    };
    Ok(text)
}

/// `Color#red` ... `Color#alpha` and their setters. `Tone` and `Rect` follow
/// the same shape; the index names the channel or field.
macro_rules! attr {
    ($kind:expr, $index:expr, $get:ident, $set:ident, double) => {
        fn $get(ruby: &Ruby, this: Value, _argv: &[Value]) -> Result<f64, Error> {
            get_float(ruby, this, $kind, $index)
        }
        fn $set(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
            set_float(ruby, this, argv, $kind, $index)
        }
    };
    ($kind:expr, $index:expr, $get:ident, $set:ident, int) => {
        fn $get(ruby: &Ruby, this: Value, _argv: &[Value]) -> Result<i64, Error> {
            get_int(ruby, this, $kind, $index)
        }
        fn $set(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
            set_int(ruby, this, argv, $kind, $index)
        }
    };
}

attr!(Kind::Color, 0, color_red, color_red_set, double);
attr!(Kind::Color, 1, color_green, color_green_set, double);
attr!(Kind::Color, 2, color_blue, color_blue_set, double);
attr!(Kind::Color, 3, color_alpha, color_alpha_set, double);

attr!(Kind::Tone, 0, tone_red, tone_red_set, double);
attr!(Kind::Tone, 1, tone_green, tone_green_set, double);
attr!(Kind::Tone, 2, tone_blue, tone_blue_set, double);
attr!(Kind::Tone, 3, tone_gray, tone_gray_set, double);

attr!(Kind::Rect, 0, rect_x, rect_x_set, int);
attr!(Kind::Rect, 1, rect_y, rect_y_set, int);
attr!(Kind::Rect, 2, rect_width, rect_width_set, int);
attr!(Kind::Rect, 3, rect_height, rect_height_set, int);

fn color_initialize(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    initialize(
        ruby,
        this,
        argv,
        Kind::Color,
        "fff|f",
        [0.0, 0.0, 0.0, 255.0],
    )
}
fn tone_initialize(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    initialize(ruby, this, argv, Kind::Tone, "fff|f", [0.0, 0.0, 0.0, 0.0])
}
fn rect_initialize(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    initialize(ruby, this, argv, Kind::Rect, "iiii", [0.0; 4])
}

fn color_set(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    set_all(
        ruby,
        this,
        argv,
        Kind::Color,
        "fff|f",
        [0.0, 0.0, 0.0, 255.0],
    )
}
fn tone_set(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    set_all(ruby, this, argv, Kind::Tone, "fff|f", [0.0, 0.0, 0.0, 0.0])
}
fn rect_set(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    set_all(ruby, this, argv, Kind::Rect, "iiii", [0.0; 4])
}

fn color_initialize_copy(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    binding::init_copy(ruby, this, argv, Kind::Color)
}
fn tone_initialize_copy(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    binding::init_copy(ruby, this, argv, Kind::Tone)
}
fn rect_initialize_copy(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    binding::init_copy(ruby, this, argv, Kind::Rect)
}

fn color_eq(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<bool, Error> {
    equal(ruby, this, argv, Kind::Color)
}
fn tone_eq(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<bool, Error> {
    equal(ruby, this, argv, Kind::Tone)
}
fn rect_eq(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<bool, Error> {
    equal(ruby, this, argv, Kind::Rect)
}

fn color_to_s(ruby: &Ruby, this: Value, _argv: &[Value]) -> Result<String, Error> {
    stringify(ruby, this, Kind::Color)
}
fn tone_to_s(ruby: &Ruby, this: Value, _argv: &[Value]) -> Result<String, Error> {
    stringify(ruby, this, Kind::Tone)
}
fn rect_to_s(ruby: &Ruby, this: Value, _argv: &[Value]) -> Result<String, Error> {
    stringify(ruby, this, Kind::Rect)
}

fn rect_empty(ruby: &Ruby, this: Value, _argv: &[Value]) -> Result<Value, Error> {
    let object = binding::object(ruby, this, Kind::Rect)?;
    values::get().rect_empty(object);
    Ok(this)
}

/// `Klass#_dump` (serializable-binding.h): the Marshal form. The engine writes
/// it; it cannot refuse an object it holds (a form it cannot write aborts in
/// the C++, as `SusanooHost::missingData` does).
fn color_dump(ruby: &Ruby, this: Value, _argv: &[Value]) -> Result<magnus::RString, Error> {
    dump_of(ruby, this, Kind::Color)
}
fn tone_dump(ruby: &Ruby, this: Value, _argv: &[Value]) -> Result<magnus::RString, Error> {
    dump_of(ruby, this, Kind::Tone)
}
fn rect_dump(ruby: &Ruby, this: Value, _argv: &[Value]) -> Result<magnus::RString, Error> {
    dump_of(ruby, this, Kind::Rect)
}

fn dump_of(ruby: &Ruby, this: Value, kind: Kind) -> Result<magnus::RString, Error> {
    let object = binding::object(ruby, this, kind)?;
    binding::dump(ruby, object, None)
}

fn color_load(ruby: &Ruby, class: Value, argv: &[Value]) -> Result<Value, Error> {
    let class = RClass::try_convert(class)?;
    binding::load(
        ruby,
        class,
        argv,
        Kind::Color,
        Failure::Argument("Color: Serialized data invalid".into()),
    )
}
fn tone_load(ruby: &Ruby, class: Value, argv: &[Value]) -> Result<Value, Error> {
    let class = RClass::try_convert(class)?;
    binding::load(
        ruby,
        class,
        argv,
        Kind::Tone,
        Failure::Argument("Tone: Serialized data invalid".into()),
    )
}
fn rect_load(ruby: &Ruby, class: Value, argv: &[Value]) -> Result<Value, Error> {
    let class = RClass::try_convert(class)?;
    binding::load(
        ruby,
        class,
        argv,
        Kind::Rect,
        Failure::Argument("Rect: Serialized data invalid".into()),
    )
}

/// Defines Color, Tone and Rect with their methods, in the order the C++
/// defines them. The classes already exist (value-types.cpp), with their
/// allocators; this only adds the methods.
pub fn define(ruby: &Ruby) -> Result<(), Error> {
    let color = ruby.define_class("Color", ruby.class_object())?;
    color.define_method("red", method!(color_red, -1))?;
    color.define_method("red=", method!(color_red_set, -1))?;
    color.define_method("green", method!(color_green, -1))?;
    color.define_method("green=", method!(color_green_set, -1))?;
    color.define_method("blue", method!(color_blue, -1))?;
    color.define_method("blue=", method!(color_blue_set, -1))?;
    color.define_method("alpha", method!(color_alpha, -1))?;
    color.define_method("alpha=", method!(color_alpha_set, -1))?;
    color.define_method("initialize", method!(color_initialize, -1))?;
    color.define_method("set", method!(color_set, -1))?;
    color.define_method("initialize_copy", method!(color_initialize_copy, -1))?;
    color.define_method("==", method!(color_eq, -1))?;
    color.define_method("===", method!(color_eq, -1))?;
    color.define_method("eql?", method!(color_eq, -1))?;
    color.define_method("to_s", stringify_method!(color_to_s))?;
    color.define_method("inspect", stringify_method!(color_to_s))?;
    color.define_method("_dump", method!(color_dump, -1))?;
    color.define_singleton_method("_load", method!(color_load, -1))?;

    let tone = ruby.define_class("Tone", ruby.class_object())?;
    tone.define_method("red", method!(tone_red, -1))?;
    tone.define_method("red=", method!(tone_red_set, -1))?;
    tone.define_method("green", method!(tone_green, -1))?;
    tone.define_method("green=", method!(tone_green_set, -1))?;
    tone.define_method("blue", method!(tone_blue, -1))?;
    tone.define_method("blue=", method!(tone_blue_set, -1))?;
    tone.define_method("gray", method!(tone_gray, -1))?;
    tone.define_method("gray=", method!(tone_gray_set, -1))?;
    tone.define_method("initialize", method!(tone_initialize, -1))?;
    tone.define_method("set", method!(tone_set, -1))?;
    tone.define_method("initialize_copy", method!(tone_initialize_copy, -1))?;
    tone.define_method("==", method!(tone_eq, -1))?;
    tone.define_method("===", method!(tone_eq, -1))?;
    tone.define_method("eql?", method!(tone_eq, -1))?;
    tone.define_method("to_s", stringify_method!(tone_to_s))?;
    tone.define_method("inspect", stringify_method!(tone_to_s))?;
    tone.define_method("_dump", method!(tone_dump, -1))?;
    tone.define_singleton_method("_load", method!(tone_load, -1))?;

    let rect = ruby.define_class("Rect", ruby.class_object())?;
    rect.define_method("x", method!(rect_x, -1))?;
    rect.define_method("x=", method!(rect_x_set, -1))?;
    rect.define_method("y", method!(rect_y, -1))?;
    rect.define_method("y=", method!(rect_y_set, -1))?;
    rect.define_method("width", method!(rect_width, -1))?;
    rect.define_method("width=", method!(rect_width_set, -1))?;
    rect.define_method("height", method!(rect_height, -1))?;
    rect.define_method("height=", method!(rect_height_set, -1))?;
    rect.define_method("initialize", method!(rect_initialize, -1))?;
    rect.define_method("set", method!(rect_set, -1))?;
    rect.define_method("initialize_copy", method!(rect_initialize_copy, -1))?;
    rect.define_method("==", method!(rect_eq, -1))?;
    rect.define_method("===", method!(rect_eq, -1))?;
    rect.define_method("eql?", method!(rect_eq, -1))?;
    rect.define_method("to_s", stringify_method!(rect_to_s))?;
    rect.define_method("inspect", stringify_method!(rect_to_s))?;
    rect.define_method("empty", method!(rect_empty, -1))?;
    rect.define_method("_dump", method!(rect_dump, -1))?;
    rect.define_singleton_method("_load", method!(rect_load, -1))?;
    Ok(())
}
