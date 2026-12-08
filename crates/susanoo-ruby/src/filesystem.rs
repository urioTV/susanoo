//! `FileInt`, `Kernel.load_data`, `Kernel.save_data` and the `Marshal.load` that
//! makes every string it returns UTF-8: the methods of
//! `runtime/mkxp-z/binding/filesystem-binding.cpp`, written in Rust.
//!
//! The game's files are the host's. A `FileInt` holds the host's file handle
//! (`MkxpzHostVfs`), opened through the engine's name normalisation, and reads,
//! seeks and closes through the same table. Nothing is written into a game
//! folder: `save_data` writes with Ruby's own `File.open`, as the C++ did.
//!
//! Behaviour kept from the C++:
//! - `FileInt#read([length])`: `-1` (the default) reads to the end; the length is
//!   `end - cur` after a seek to the end (the host's `length` when that seek
//!   fails, as with encrypted archives); a length of 0 gives `nil`.
//! - `getbyte` gives the next byte or `nil`; `binmode` does nothing; `close`
//!   closes the handle and a second close does nothing.
//! - A `FileInt` that was never opened (`FileInt.allocate`) raises
//!   `RGSSError: disposed fileInt` from `read`, `getbyte` and `close`; `binmode`
//!   does not check, as in the C++.
//! - `Kernel.load_data(name, raw = false)` opens the file, reads all of it and
//!   unmarshals it unless `raw`; the handle is closed in both cases.
//! - `Kernel.save_data(obj, name)`: `Marshal.dump(obj, File.open(name, "wb"))`,
//!   then `IO#close`.
//! - `Marshal.load(port)`: the built-in `load`, kept as `_mkxp_load_alias`, with
//!   a proc that re-tags every binary string as UTF-8 as it is read.

use std::cell::RefCell;
use std::ffi::{CString, c_int, c_long, c_void};

use magnus::rb_sys::{AsRawValue, FromRawValue};
use magnus::typed_data::Obj;
use magnus::{
    DataTypeFunctions, Error, Module, RModule, RString, Ruby, TypedData, Value, function, method,
    prelude::*,
};
use rb_sys::VALUE;

use crate::binding::{self, Failure};
use crate::host::{self, HostVfs};

/// `DS_SEEK_*`: the origins of a seek.
const SEEK_SET: i32 = 0;
const SEEK_CUR: i32 = 1;
const SEEK_END: i32 = 2;

/// An open game file: the host's handle, closed when the port is dropped or
/// closed. The C++ `DataStream` of `physRead`/`physSeek`, with the same answers
/// once the handle is gone (-1 for positions, 0 bytes for reads).
pub struct Port {
    vfs: &'static HostVfs,
    file: Option<usize>,
}

impl Port {
    /// The host's file, as a pointer.
    fn raw(&self) -> Option<*mut c_void> {
        self.file.map(|file| file as *mut c_void)
    }

    /// `dsTell`: the position, or -1.
    fn tell(&self) -> i64 {
        match self.raw() {
            Some(file) => unsafe { (self.vfs.tell)(file) },
            None => -1,
        }
    }

    /// `dsSize`: the total length, or -1.
    fn length(&self) -> i64 {
        match self.raw() {
            Some(file) => unsafe { (self.vfs.length)(file) },
            None => -1,
        }
    }

    /// `dsSeek` (`physSeek`): moves to `offset` from `whence`; the new position,
    /// or -1 when the host refuses it.
    fn seek(&self, offset: i64, whence: i32) -> i64 {
        let Some(file) = self.raw() else {
            return -1;
        };
        let base = match whence {
            SEEK_CUR => self.tell(),
            SEEK_END => self.length(),
            SEEK_SET => 0,
            _ => 0,
        };
        let moved = unsafe { (self.vfs.seek)(file, (base + offset) as u64) };
        if moved != 0 { self.tell() } else { -1 }
    }

    /// `dsRead` of `buffer.len()` bytes, without the GVL released (the byte
    /// reads). A failed read counts as no bytes, as `physRead` gave them.
    fn read_now(&self, buffer: &mut [u8]) -> usize {
        let Some(file) = self.raw() else {
            return 0;
        };
        let count = unsafe { (self.vfs.read)(file, buffer.as_mut_ptr(), buffer.len() as u64) };
        if count == -1 { 0 } else { count as usize }
    }

    /// The same read with the GVL released: `fileIntRead`'s bulk read, which
    /// may wait for the disk.
    fn read(&self, buffer: &mut [u8]) -> usize {
        host::without_gvl(|| self.read_now(buffer)).unwrap_or(0)
    }

    /// `dsClose`: closes the handle. A second close does nothing.
    fn close(&mut self) {
        if let Some(file) = self.file.take() {
            unsafe { (self.vfs.close)(file as *mut c_void) };
        }
    }
}

impl Drop for Port {
    fn drop(&mut self) {
        self.close();
    }
}

/// The `FileInt` object. `None` is the C++ NULL private data (never opened):
/// every method that needs the stream then raises `disposed fileInt`.
#[derive(TypedData, DataTypeFunctions)]
#[magnus(class = "FileInt", free_immediately, size)]
pub struct FileInt {
    port: RefCell<Option<Port>>,
}

impl Default for FileInt {
    fn default() -> Self {
        Self {
            port: RefCell::new(None),
        }
    }
}

/// `disposed fileInt`: `getPrivateData` on a `FileInt` with no stream.
fn disposed(ruby: &Ruby) -> Error {
    binding::fail(ruby, Failure::Rgss(binding::disposed_message("FileInt")))
}

/// `NUM` of the C++ `(end - cur)` into an `int`: the truncation is the C's.
fn remaining(cur: i64, end: i64) -> i32 {
    (end - cur) as i32
}

/// `fileIntRead`: reads `length` bytes, or to the end for `-1`. `nil` for a
/// zero length; a short read gives the bytes that came.
fn read_port(ruby: &Ruby, port: &Port, length: i32) -> Result<Value, Error> {
    let mut length = length;
    if length == -1 {
        let cur = port.tell();
        let mut end = port.seek(0, SEEK_END);
        // Sometimes the seek fails for no reason with encrypted archives; the
        // length is then asked of the host.
        if end < 0 {
            end = port.length();
        }
        length = remaining(cur, end);
        port.seek(cur, SEEK_SET);
    }
    if length == 0 {
        return Ok(ruby.qnil().as_value());
    }
    // rb_str_new(0, length): a negative length raises Ruby's own ArgumentError.
    let string =
        binding::protect_raw(|| unsafe { rb_sys::rb_str_new(std::ptr::null(), length as c_long) })?;
    let raw = string.as_raw();
    let buffer = unsafe {
        std::slice::from_raw_parts_mut(rb_sys::RSTRING_PTR(raw) as *mut u8, length as usize)
    };
    let read = port.read(buffer);
    if read < length as usize {
        binding::protect_raw(|| unsafe {
            rb_sys::rb_str_set_len(raw, read as c_long);
            raw
        })?;
    }
    Ok(string)
}

/// `kernelLoadDataInt`: the file's bytes, unmarshalled unless `raw`. The port
/// closes when it goes out of scope, after the unmarshal.
pub fn load_data(ruby: &Ruby, path: &[u8], raw: bool) -> Result<Value, Error> {
    let table = host::engine(ruby)?;
    let vfs = host::vfs(ruby)?;
    let name = CString::new(host::until_nul(path).to_vec())
        .map_err(|_| Error::new(ruby.exception_arg_error(), "file name contains a NUL byte"))?;
    let handle = unsafe { (table.open_read)(name.as_ptr()) };
    if handle.is_null() {
        return Err(no_file(ruby, path));
    }
    let port = Port {
        vfs,
        file: Some(handle as usize),
    };
    let data = read_port(ruby, &port, -1)?;
    if raw {
        return Ok(data);
    }
    let marshal: RModule = ruby.class_object().const_get("Marshal")?;
    marshal.funcall("load", (data,))
}

/// The engine's `NoFileError`: `Errno::ENOENT` with the file name, which the
/// C++ built with `Errno::ENOENT.new(name)`.
pub(crate) fn no_file(ruby: &Ruby, path: &[u8]) -> Error {
    let name = String::from_utf8_lossy(host::until_nul(path)).into_owned();
    match enoent_class(ruby) {
        Ok(class) => Error::new(class, name),
        Err(_) => Error::new(ruby.exception_runtime_error(), name),
    }
}

fn enoent_class(ruby: &Ruby) -> Result<magnus::ExceptionClass, Error> {
    let errno: RModule = ruby.class_object().const_get("Errno")?;
    errno.const_get("ENOENT")
}

/// `rb_error_arity`-style count error for the methods that check their count
/// themselves (`rb_scan_args`'s `wrong number of arguments (given N, expected M..K)`).
fn count_error(ruby: &Ruby, given: usize, min: usize, max: usize) -> Error {
    binding::arg_error(ruby, binding::ArgError::WrongRange { given, min, max })
}

/// `Kernel.load_data(name, raw = false)`. The arity is `rb_scan_args("11")`,
/// whose message is the `(given N, expected 1..2)` form.
fn kernel_load_data(ruby: &Ruby, argv: &[Value]) -> Result<Value, Error> {
    binding::arity_range(argv.len(), 1, 2).map_err(|error| binding::arg_error(ruby, error))?;
    let filename = string_value(ruby, argv[0])?;
    let raw = if argv.len() == 2 {
        binding::bool_value(ruby, argv[1])?
    } else {
        false
    };
    let bytes = unsafe { filename.as_slice() }.to_vec();
    load_data(ruby, &bytes, raw)
}

/// `Kernel.save_data(obj, name)`.
fn kernel_save_data(ruby: &Ruby, argv: &[Value]) -> Result<Value, Error> {
    let args = binding::scan(ruby, argv, "oS")?;
    let obj = args
        .value(0)
        .ok_or_else(|| count_error(ruby, argv.len(), 2, 2))?;
    let name = args
        .string(1)
        .ok_or_else(|| count_error(ruby, argv.len(), 2, 2))?;
    // rb_file_open_str(name, "wb"): File.open(name, "wb").
    let file: Value = ruby
        .class_file()
        .funcall("open", (name, ruby.str_new("wb")))?;
    let marshal: RModule = ruby.class_object().const_get("Marshal")?;
    let _: Value = marshal.funcall("dump", (obj, file))?;
    // rb_io_close(file), not a method call: the C++ closed the IO directly.
    binding::protect_raw(|| unsafe { rb_sys::rb_io_close(file.as_raw()) })?;
    Ok(ruby.qnil().as_value())
}

/// `SafeStringValue`: the argument as a String, through `to_str` as Ruby does,
/// or Ruby's TypeError.
fn string_value(ruby: &Ruby, value: Value) -> Result<RString, Error> {
    let mut raw = value.as_raw();
    let converted = binding::protect_raw(|| unsafe { rb_sys::rb_string_value(&mut raw) })?;
    RString::from_value(converted).ok_or_else(|| {
        Error::new(
            ruby.exception_type_error(),
            "no implicit conversion into String",
        )
    })
}

/// The block of `Marshal.load`'s proc (`stringForceUTF8`): a binary string
/// becomes UTF-8 in place; the value is returned as it came.
unsafe extern "C" fn force_utf8(
    yielded: VALUE,
    _callback: VALUE,
    _argc: c_int,
    _argv: *const VALUE,
    _blockarg: VALUE,
) -> VALUE {
    let value = unsafe { Value::from_raw(yielded) };
    if RString::from_value(value).is_some()
        && unsafe { rb_sys::rb_enc_get_index(yielded) }
            == unsafe { rb_sys::rb_ascii8bit_encindex() }
    {
        unsafe { rb_sys::rb_enc_associate_index(yielded, rb_sys::rb_utf8_encindex()) };
    }
    yielded
}

/// `Marshal.load(port)`: exactly one argument (`rb_get_args("o")`), then the
/// built-in load with the UTF-8 proc.
fn marshal_load(ruby: &Ruby, argv: &[Value]) -> Result<Value, Error> {
    let args = binding::scan(ruby, argv, "o")?;
    let port = args
        .value(0)
        .ok_or_else(|| count_error(ruby, argv.len(), 1, 1))?;
    let nil = ruby.qnil().as_value().as_raw();
    let proc_ = binding::protect_raw(|| unsafe { rb_sys::rb_proc_new(Some(force_utf8), nil) })?;
    let marshal: RModule = ruby.class_object().const_get("Marshal")?;
    marshal.funcall("_mkxp_load_alias", (port, proc_))
}

/// `FileInt#read([length])`: `rb_get_args("|i")` first, then the stream.
fn file_int_read(ruby: &Ruby, this: Obj<FileInt>, argv: &[Value]) -> Result<Value, Error> {
    let args = binding::scan(ruby, argv, "|i")?;
    let length = if args.is_empty() { -1 } else { args.int(0) };
    let slot = this.port.borrow();
    let port = slot.as_ref().ok_or_else(|| disposed(ruby))?;
    read_port(ruby, port, length)
}

/// `FileInt#getbyte`: the next byte, or `nil` at the end. Any arguments are
/// ignored (the C++ method takes `-1`).
fn file_int_getbyte(ruby: &Ruby, this: Obj<FileInt>, _argv: &[Value]) -> Result<Value, Error> {
    let slot = this.port.borrow();
    let port = slot.as_ref().ok_or_else(|| disposed(ruby))?;
    let mut byte = [0u8; 1];
    if port.read_now(&mut byte) == 1 {
        Ok(ruby.integer_from_i64(byte[0] as i64).as_value())
    } else {
        Ok(ruby.qnil().as_value())
    }
}

/// `FileInt#binmode`: does nothing, and checks nothing (`RB_UNUSED_PARAM`).
fn file_int_binmode(ruby: &Ruby, _this: Value, _argv: &[Value]) -> Result<Value, Error> {
    Ok(ruby.qnil().as_value())
}

/// `FileInt#close`: closes the handle; `disposed` when the object never had one.
fn file_int_close(ruby: &Ruby, this: Obj<FileInt>, _argv: &[Value]) -> Result<Value, Error> {
    let mut slot = this.port.borrow_mut();
    let port = slot.as_mut().ok_or_else(|| disposed(ruby))?;
    port.close();
    Ok(ruby.qnil().as_value())
}

/// Defines `FileInt` (a subclass of `IO`), `Kernel.load_data`/`save_data` and
/// the `Marshal.load` wrapper, in the C++'s order.
pub fn define(ruby: &Ruby) -> Result<(), Error> {
    let file_int = ruby.define_class("FileInt", ruby.class_io())?;
    file_int.define_alloc_func::<FileInt>();
    file_int.define_method("read", method!(file_int_read, -1))?;
    file_int.define_method("getbyte", method!(file_int_getbyte, -1))?;
    file_int.define_method("binmode", method!(file_int_binmode, -1))?;
    file_int.define_method("close", method!(file_int_close, -1))?;

    let kernel = ruby.module_kernel();
    kernel.define_module_function("load_data", function!(kernel_load_data, -1))?;
    kernel.define_module_function("save_data", function!(kernel_save_data, -1))?;

    let marshal: RModule = ruby.class_object().const_get("Marshal")?;
    marshal
        .singleton_class()?
        .define_alias("_mkxp_load_alias", "load")?;
    marshal.define_module_function("load", function!(marshal_load, -1))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remaining_truncates_to_a_c_int() {
        assert_eq!(remaining(10, 110), 100);
        assert_eq!(remaining(0, 0), 0);
        // (end - cur) as int: the C++ kept the low 32 bits.
        assert_eq!(remaining(0, 1 << 32), 0);
        assert_eq!(remaining(5, 3), -2);
    }
}
