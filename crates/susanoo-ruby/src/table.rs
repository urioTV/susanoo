//! `Table`: the methods of `runtime/mkxp-z/binding/table-binding.cpp`, written in
//! Rust. The table itself is the engine's (the old host ABI, `Table` in
//! `src/etc/table.cpp`, held by the host).
//!
//! Behaviour kept from the C++:
//! - `Table.new(x [, y [, z]])`: one to three sizes, each `max(0, NUM2INT)`; y
//!   and z default to 1. Any other count raises
//!   `ArgumentError: wrong number of arguments (given N, expected 1..3)`.
//!   Reinitialising resizes the same table.
//! - `resize` takes the same arguments and returns nil; the object check comes
//!   before the argument check.
//! - `xsize`, `ysize`, `zsize`: the sizes (any arguments are ignored).
//! - `[x [, y [, z]]]`: the element, or nil outside the table. Each index is
//!   `NUM2INT`. More than three indices is `wrong number of arguments`.
//! - `[x [, y [, z]]] = value`: with two arguments `[x] = value`, three
//!   `[x, y] = value`, four `[x, y, z] = value`; five or more are read as two
//!   (the C++ `default:` falls through to `case 2`). It returns the last argument
//!   as given. Writes outside the table do nothing.
//! - `_dump` and `_load` use the Marshal form the host writes and reads;
//!   `_load` of refused data raises `RGSSError: Marshal: Table: bad file format`
//!   and a form the engine cannot write raises `MKXPError`.

use magnus::{Error, RClass, Ruby, Value, method, prelude::*};

use crate::binding::{self, ArgError, Failure};
use crate::engine::Kind;
use crate::values::{self, Handle};

/// `num2TableSize`: `max(0, NUM2INT(v))`.
fn table_size_arg(value: Value) -> Result<i32, Error> {
    Ok(binding::num2int(value)?.max(0))
}

/// `parseArgsTableSizes`: one to three sizes, y and z defaulting to 1. The
/// conversions run z, y, x (the C++ fall-through order).
fn sizes(ruby: &Ruby, argv: &[Value]) -> Result<[i32; 3], Error> {
    binding::arity_range(argv.len(), 1, 3).map_err(|error| binding::arg_error(ruby, error))?;
    let mut dims = [0, 1, 1];
    if argv.len() == 3 {
        dims[2] = table_size_arg(argv[2])?;
    }
    if argv.len() >= 2 {
        dims[1] = table_size_arg(argv[1])?;
    }
    dims[0] = table_size_arg(argv[0])?;
    Ok(dims)
}

/// The table's sizes as the engine has them.
fn dims_of(object: Handle) -> [i32; 3] {
    values::get().table_size(object)
}

fn initialize(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    let [x, y, z] = sizes(ruby, argv)?;
    match binding::handle_or_none(this, Kind::Table) {
        None => {
            let made = values::get().make(Kind::Table, Some([x as f64, y as f64, z as f64, 0.0]));
            // SAFETY: `this` is a Table (the method's receiver) that holds no
            // object, and `made` is fresh; ownership passes to `this`.
            unsafe { binding::adopt(this, Kind::Table, made) };
        }
        Some(existing) => values::get().table_resize(existing, x, y, z),
    }
    Ok(this)
}

fn resize(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    // The C++ checked the object before the arguments; keep that order, but
    // drop the handle: `sizes` runs `NUM2INT`, which calls the game's `to_int`
    // for a foreign object, and that code may reinitialise (resize) the table.
    binding::object(ruby, this, Kind::Table)?;
    let [x, y, z] = sizes(ruby, argv)?;
    // The handle used is taken after the coercions, never before them.
    let table = binding::object(ruby, this, Kind::Table)?;
    values::get().table_resize(table, x, y, z);
    Ok(ruby.qnil().as_value())
}

fn size_of_axis(ruby: &Ruby, this: Value, axis: usize) -> Result<i32, Error> {
    let table = binding::object(ruby, this, Kind::Table)?;
    Ok(dims_of(table)[axis])
}
fn xsize(ruby: &Ruby, this: Value, _argv: &[Value]) -> Result<i64, Error> {
    Ok(size_of_axis(ruby, this, 0)? as i64)
}
fn ysize(ruby: &Ruby, this: Value, _argv: &[Value]) -> Result<i64, Error> {
    Ok(size_of_axis(ruby, this, 1)? as i64)
}
fn zsize(ruby: &Ruby, this: Value, _argv: &[Value]) -> Result<i64, Error> {
    Ok(size_of_axis(ruby, this, 2)? as i64)
}

/// `Table#[]`. The C++ reads `argv[0]` without a count check; a call with no
/// index is refused here (the arity error the C++ `argc` check would give).
fn get_at(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    // Disposal first, as the C++ did; the handle itself comes after the
    // coercions (see `resize`: `NUM2INT` can run game code).
    binding::object(ruby, this, Kind::Table)?;
    if argv.is_empty() {
        return Err(binding::arg_error(
            ruby,
            ArgError::WrongNumber {
                given: 0,
                min: 1,
                max: 3,
            },
        ));
    }
    let x = binding::num2int(argv[0])?;
    let y = if argv.len() > 1 {
        binding::num2int(argv[1])?
    } else {
        0
    };
    let z = if argv.len() > 2 {
        binding::num2int(argv[2])?
    } else {
        0
    };
    if argv.len() > 3 {
        return Err(binding::arg_error(
            ruby,
            ArgError::WrongNumber {
                given: argv.len(),
                min: 1,
                max: 3,
            },
        ));
    }
    let table = binding::object(ruby, this, Kind::Table)?;
    let dims = dims_of(table);
    if x < 0 || x >= dims[0] || y < 0 || y >= dims[1] || z < 0 || z >= dims[2] {
        return Ok(ruby.qnil().as_value());
    }
    let element = values::get().table_get(table, x, y, z);
    Ok(ruby.integer_from_i64(element as i64).as_value())
}

/// `Table#[]=`. The C++ reads the arguments by count: 2 (`[x] = v`), 3
/// (`[x, y] = v`), 4 (`[x, y, z] = v`); 5 and more read as 2.
fn set_at(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    // As in `resize`: the disposal check keeps the C++'s error order, and the
    // handle used is the one taken after the coercions.
    binding::object(ruby, this, Kind::Table)?;
    if argv.len() < 2 {
        return Err(binding::arg_error(
            ruby,
            ArgError::WrongNumber {
                given: argv.len(),
                min: 2,
                max: 4,
            },
        ));
    }
    let (x, y, z, value) = match argv.len() {
        3 => (
            binding::num2int(argv[0])?,
            binding::num2int(argv[1])?,
            0,
            binding::num2int(argv[2])?,
        ),
        4 => (
            binding::num2int(argv[0])?,
            binding::num2int(argv[1])?,
            binding::num2int(argv[2])?,
            binding::num2int(argv[3])?,
        ),
        _ => (binding::num2int(argv[0])?, 0, 0, binding::num2int(argv[1])?),
    };
    let table = binding::object(ruby, this, Kind::Table)?;
    values::get().table_set(table, value, x, y, z);
    Ok(argv[argv.len() - 1])
}

/// `Table#_dump`: the Marshal form. The engine refuses a form it cannot write.
fn dump(ruby: &Ruby, this: Value, _argv: &[Value]) -> Result<magnus::RString, Error> {
    let table = binding::object(ruby, this, Kind::Table)?;
    binding::dump(
        ruby,
        table,
        Some(Failure::Mkxp("Table: cannot write its Marshal form".into())),
    )
}

/// `Table._load(data)`.
fn load(ruby: &Ruby, class: Value, argv: &[Value]) -> Result<Value, Error> {
    let class = RClass::try_convert(class)?;
    binding::load(
        ruby,
        class,
        argv,
        Kind::Table,
        Failure::Rgss("Marshal: Table: bad file format".into()),
    )
}

fn initialize_copy(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    binding::init_copy(ruby, this, argv, Kind::Table)
}

/// Defines Table with its methods. The class and its allocator exist already
/// (value-types.cpp); this adds the methods in the C++ order.
pub fn define(ruby: &Ruby) -> Result<(), Error> {
    let table = ruby.define_class("Table", ruby.class_object())?;
    table.define_singleton_method("_load", method!(load, -1))?;
    table.define_method("initialize", method!(initialize, -1))?;
    table.define_method("initialize_copy", method!(initialize_copy, -1))?;
    table.define_method("resize", method!(resize, -1))?;
    table.define_method("xsize", method!(xsize, -1))?;
    table.define_method("ysize", method!(ysize, -1))?;
    table.define_method("zsize", method!(zsize, -1))?;
    table.define_method("[]", method!(get_at, -1))?;
    table.define_method("[]=", method!(set_at, -1))?;
    table.define_method("_dump", method!(dump, -1))?;
    Ok(())
}
