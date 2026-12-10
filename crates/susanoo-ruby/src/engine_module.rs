//! The engine's own Ruby surface: `System`, `CFG`, the `Kernel` methods the
//! engine adds (`print`/`p`, or `rgss_main`/`rgss_stop`/`msgbox` from RGSS3),
//! `String#to_utf8`, and the globals — the Ruby half of
//! `runtime/mkxp-z/binding/binding-mri.cpp`, written in Rust.
//!
//! What is not a binding rule (the `module RPG` source and the engine's own
//! calls) is the host's: the table below is
//! `crates/susanoo-app/src/ruby_host.rs`'s, the file the engine's C++
//! `binding/ruby-bootstrap.cpp` used to be. The VM (`ruby_init`, `$0`, `ARGV`,
//! the load paths, `ruby_cleanup`) is `crate::vm` and the script runner that
//! reads `Scripts.rxdata` is `crate::runner`. Everything arrives through one
//! table, [`EngineRubyModule`], and the host tables it hands over
//! (`MkxpzHostCsv`, `MkxpzHostEncoding`, `MkxpzHostJson`).
//!
//! Behaviour kept from the C++, quirk by quirk:
//! - every method is defined with arity -1, as `_rb_define_module_function`
//!   did, so a method that took no arguments still accepts and ignores them
//!   (`System.delta(1, 2)`), and one that did checks them itself: either with
//!   `rb_scan_args` (`wrong number of arguments (given N, expected M)`) or with
//!   `rb_check_argc` (the same message, both are `rb_error_arity`), or with
//!   `rb_get_args` (`wrong number of arguments`, no detail, extra arguments
//!   accepted and ignored in this build).
//! - the strings those two use are `SafeStringValue`'d (`to_str`, then
//!   `TypeError: no implicit conversion of X into String`), not type-checked as
//!   `rb_get_args`' `S` letter does — `System.mount(1)` and
//!   `System.puts(1)` raise different errors, as they did.
//! - `print` and `p` do not print: they show a message box. `print` concatenates
//!   `to_s` of each argument with no separator; `p` concatenates `inspect` of
//!   each with a newline after every one, the last included (`printP` appended
//!   the separator for every argument it appended).
//! - both then run the engine's per-frame checks (`checkShutdown`,
//!   `checkReset`), which may end the game or reset the script.
//! - `Kernel#caller` calls the alias of Ruby's own `caller`, drops its first
//!   entry (the helper) and its last (`ruby:1:in 'eval'`), and blanks
//!   `:in '<main>'` from what is left, as RMXP does.
//! - `CFG` reads and writes the user's settings file: the member the file has
//!   wins for `CFG[name]`, the merged options answer for `CFG.to_hash`, and
//!   `CFG[name] = value` writes the file back.
//! - the globals are `MKXP` (true), `DEBUG` (RGSS1) or `TEST` (RGSS2 and up)
//!   from the configuration's editor flag, and `BTEST`.
//!
//! One difference from the C++: a user settings file that does not parse used
//! to throw a C++ exception out of `CFG[]` (the method was not guarded, so it
//! ended the process). It raises `MKXPError` with the parser's reason here.

use std::ffi::{CStr, CString, c_char, c_double, c_int, c_void};
use std::ptr;
use std::sync::OnceLock;

use magnus::prelude::*;
use magnus::rb_sys::{AsRawValue, FromRawValue};
use magnus::{Error, RArray, RClass, RHash, RModule, RString, Ruby, Value, method};

use crate::binding;

// --- the engine's table (susanoo-host-ruby-module.h) --------------------------

/// `MKXPZ_RUBY_NO_FAILURE`: what `MkxpzRubyFailure::classIndex` holds when the
/// call raised nothing.
pub const NO_FAILURE: c_int = -1;

/// `MkxpzRubyFailure`: what a call that can raise left behind.
#[repr(C)]
pub struct RubyFailure {
    /// An `Exception::Type` (`util/exception.h`, the engine's numbering), or
    /// `MKXPZ_RUBY_NO_FAILURE`.
    pub class_index: c_int,
    /// The message; owned by the receiver, freed with the table's `freeString`.
    pub message: *mut c_char,
}

impl RubyFailure {
    /// The failure of a call that raised nothing.
    pub fn none() -> Self {
        RubyFailure {
            class_index: NO_FAILURE,
            message: ptr::null_mut(),
        }
    }

    /// The failure of a call that raised the engine's `Exception` of
    /// `engine_type`, with `message`. The message is an owned C string the
    /// receiver frees with the table's `freeString` (the same allocation the
    /// C++ made with `malloc`), and a message with an interior NUL is cut at
    /// it, as a C string is.
    pub fn raised(engine_type: c_int, message: impl Into<String>) -> Self {
        let message = CString::new(message.into())
            .map(|text| text.into_raw())
            .unwrap_or(ptr::null_mut());
        RubyFailure {
            class_index: engine_type,
            message,
        }
    }
}

/// `MkxpzEngineRubyModule`, in the header's order. Append only.
#[repr(C)]
pub struct EngineRubyModule {
    pub rgss_version: unsafe extern "C" fn() -> i32,
    pub run_time: unsafe extern "C" fn() -> c_double,
    pub version: unsafe extern "C" fn() -> *const c_char,
    pub platform: unsafe extern "C" fn() -> i32,
    pub is_rosetta: unsafe extern "C" fn() -> i32,
    pub is_wine: unsafe extern "C" fn() -> i32,
    pub real_host_type: unsafe extern "C" fn() -> i32,
    pub system_language: unsafe extern "C" fn() -> *mut c_char,
    pub user_name: unsafe extern "C" fn() -> *mut c_char,
    pub cpu_count: unsafe extern "C" fn() -> i32,
    pub system_ram: unsafe extern "C" fn() -> i32,
    pub power: unsafe extern "C" fn(*mut i32, *mut i32, *mut i32),
    pub game_title: unsafe extern "C" fn() -> *mut c_char,
    pub window_title: unsafe extern "C" fn() -> *mut c_char,
    pub user_conf_path: unsafe extern "C" fn() -> *mut c_char,
    pub editor_flags: unsafe extern "C" fn(*mut i32, *mut i32),
    pub raw_settings: unsafe extern "C" fn() -> JsonValue,
    pub raw_setting: unsafe extern "C" fn(*const c_char) -> JsonValue,
    pub data_directory: unsafe extern "C" fn() -> *mut c_char,
    pub file_exists: unsafe extern "C" fn(*const c_char) -> i32,
    pub desensitize: unsafe extern "C" fn(*const c_char) -> *mut c_char,
    pub mount: unsafe extern "C" fn(*const c_char, *const c_char, i32, *mut RubyFailure),
    pub unmount: unsafe extern "C" fn(*const c_char, i32, *mut RubyFailure),
    pub reload_path_cache: unsafe extern "C" fn(),
    pub set_default_font_family: unsafe extern "C" fn(*const c_char),
    pub request_window_rename: unsafe extern "C" fn(*const c_char),
    pub request_settings_menu: unsafe extern "C" fn(),
    pub show_message_box: unsafe extern "C" fn(*const c_char),
    pub check_shutdown: unsafe extern "C" fn(*mut RubyFailure),
    pub check_reset: unsafe extern "C" fn(*mut RubyFailure),
    pub graphics_update: unsafe extern "C" fn(*mut RubyFailure),
    pub run_postload_scripts: unsafe extern "C" fn(),
    pub rpg_module: unsafe extern "C" fn(*mut usize) -> *const c_char,
    pub debug: unsafe extern "C" fn(*const c_char),
    pub csv: unsafe extern "C" fn() -> *const c_void,
    pub encoding: unsafe extern "C" fn() -> *const c_void,
    pub json: unsafe extern "C" fn() -> *const c_void,
    pub free_string: unsafe extern "C" fn(*mut c_char),
    pub launch: unsafe extern "C" fn(*const c_char) -> i32,
}

static MODULE: OnceLock<&'static EngineRubyModule> = OnceLock::new();

/// Hands the engine's table to this module. The first table installed is kept.
pub fn install(table: &'static EngineRubyModule) {
    let _ = MODULE.set(table);
}

/// The installed table; a `RuntimeError` when the host installed none (a host
/// bug: the engine always hands it over before it defines anything).
pub(crate) fn engine(ruby: &Ruby) -> Result<&'static EngineRubyModule, Error> {
    MODULE.get().copied().ok_or_else(|| {
        Error::new(
            ruby.exception_runtime_error(),
            "susanoo-ruby: the engine's Ruby module table was not installed",
        )
    })
}

// --- the host tables the module reads ----------------------------------------

/// `MkxpzHostEncoding` (the old host ABI).
#[repr(C)]
struct HostEncoding {
    to_utf8:
        unsafe extern "C" fn(*const u8, usize, *const c_char, *mut *mut u8, *mut usize) -> c_int,
    release: unsafe extern "C" fn(*mut u8, usize),
}

/// `MkxpzCsvTable` (susanoo-host-csv.h).
#[repr(C)]
struct CsvTable {
    rows: i32,
    cols: i32,
    offsets: *const u32,
    lengths: *const u32,
    cells: *const c_char,
}

/// `MkxpzHostCsv` (susanoo-host-csv.h).
#[repr(C)]
struct HostCsv {
    parse: unsafe extern "C" fn(
        *mut c_void,
        *const c_char,
        usize,
        *mut CsvTable,
        *mut *mut c_char,
    ) -> c_int,
    free: unsafe extern "C" fn(*mut c_void, *mut CsvTable),
    free_string: unsafe extern "C" fn(*mut c_void, *mut c_char),
    user: *mut c_void,
}

/// `MkxpzJsonValue` (susanoo-host-json.h): a handle in the host's store.
type JsonValue = u64;

const JSON_NULL: i32 = 0;
const JSON_BOOLEAN: i32 = 1;
const JSON_NUMBER: i32 = 2;
const JSON_STRING: i32 = 3;
const JSON_ARRAY: i32 = 4;
const JSON_OBJECT: i32 = 5;
const JSON_INTEGER: i32 = 6;

/// `MkxpzHostJson` (susanoo-host-json.h), in the header's order.
#[repr(C)]
struct HostJson {
    parse: unsafe extern "C" fn(*mut c_void, *const c_char, usize, *mut *mut c_char) -> JsonValue,
    null_value: unsafe extern "C" fn(*mut c_void) -> JsonValue,
    boolean: unsafe extern "C" fn(*mut c_void, c_int) -> JsonValue,
    number: unsafe extern "C" fn(*mut c_void, c_double) -> JsonValue,
    integer: unsafe extern "C" fn(*mut c_void, i32) -> JsonValue,
    string: unsafe extern "C" fn(*mut c_void, *const c_char, usize) -> JsonValue,
    array: unsafe extern "C" fn(*mut c_void) -> JsonValue,
    object: unsafe extern "C" fn(*mut c_void) -> JsonValue,
    release: unsafe extern "C" fn(*mut c_void, JsonValue),
    duplicate: unsafe extern "C" fn(*mut c_void, JsonValue) -> JsonValue,
    kind: unsafe extern "C" fn(*mut c_void, JsonValue) -> c_int,
    boolean_value: unsafe extern "C" fn(*mut c_void, JsonValue) -> c_int,
    number_value: unsafe extern "C" fn(*mut c_void, JsonValue) -> c_double,
    integer_value: unsafe extern "C" fn(*mut c_void, JsonValue) -> i32,
    string_value: unsafe extern "C" fn(*mut c_void, JsonValue, *mut usize) -> *const c_char,
    size: unsafe extern "C" fn(*mut c_void, JsonValue) -> c_int,
    member: unsafe extern "C" fn(*mut c_void, JsonValue, *const c_char, c_int) -> JsonValue,
    set_member: unsafe extern "C" fn(*mut c_void, JsonValue, *const c_char, JsonValue),
    member_at: unsafe extern "C" fn(*mut c_void, JsonValue, c_int, *mut *const c_char) -> JsonValue,
    element: unsafe extern "C" fn(*mut c_void, JsonValue, c_int) -> JsonValue,
    set_element: unsafe extern "C" fn(*mut c_void, JsonValue, c_int, JsonValue),
    push: unsafe extern "C" fn(*mut c_void, JsonValue, JsonValue),
    merge: unsafe extern "C" fn(*mut c_void, JsonValue, JsonValue) -> *mut c_char,
    stringify: unsafe extern "C" fn(*mut c_void, JsonValue, c_int) -> *mut c_char,
    free_string: unsafe extern "C" fn(*mut c_void, *mut c_char),
    user: *mut c_void,
}

/// The host's table behind one of the table's getters; a `MKXPError` when the
/// host installed none (which the engine says the same way the C++ did).
fn host_table<T>(
    ruby: &Ruby,
    getter: unsafe extern "C" fn() -> *const c_void,
    what: &str,
) -> Result<&'static T, Error> {
    let table = unsafe { getter() };
    if table.is_null() {
        return Err(binding::fail(
            ruby,
            binding::Failure::Mkxp(format!("No {what} support")),
        ));
    }
    Ok(unsafe { &*(table as *const T) })
}

fn csv_table(ruby: &Ruby) -> Result<&'static HostCsv, Error> {
    host_table(ruby, engine(ruby)?.csv, "CSV")
}

fn encoding_table(ruby: &Ruby) -> Result<&'static HostEncoding, Error> {
    host_table(ruby, engine(ruby)?.encoding, "text encoding")
}

fn json_table(ruby: &Ruby) -> Result<&'static HostJson, Error> {
    host_table(ruby, engine(ruby)?.json, "JSON")
}

// --- helpers -------------------------------------------------------------------

/// The bytes up to the first NUL, as the C++ read every string it passed to the
/// engine or the host (`RSTRING_PTR` on a C string).
fn until_nul(bytes: &[u8]) -> &[u8] {
    match bytes.iter().position(|&b| b == 0) {
        Some(end) => &bytes[..end],
        None => bytes,
    }
}

/// A UTF-8 string from bytes the engine or the host produced: what
/// `rb_utf8_str_new`/`rb_utf8_str_new_cstr` make, with no validation, as those
/// do.
pub(crate) fn utf8_str(ruby: &Ruby, bytes: &[u8]) -> RString {
    ruby.enc_str_new(bytes, ruby.utf8_encindex())
}

/// The bytes of a Ruby string, up to the first NUL (a C string).
fn c_bytes(string: RString) -> Vec<u8> {
    until_nul(unsafe { string.as_slice() }).to_vec()
}

/// A Rust string as a C string for the engine: cut at the first NUL, as every
/// call of the table receives it.
fn c_text(bytes: &[u8]) -> CString {
    CString::new(until_nul(bytes)).expect("no NUL left in the middle")
}

/// `SafeStringValue`: a String as it is, anything else through `to_str`, with
/// Ruby's own `TypeError` when that is not possible.
fn safe_string(ruby: &Ruby, value: Value) -> Result<RString, Error> {
    if let Some(string) = RString::from_value(value) {
        return Ok(string);
    }
    // rb_convert_type(v, T_STRING, "String", "to_str").
    let class = value.class();
    let class = unsafe { class.name() }.into_owned();
    if !value.respond_to("to_str", false).unwrap_or(false) {
        return Err(Error::new(
            ruby.exception_type_error(),
            format!("no implicit conversion of {class} into String"),
        ));
    }
    let converted: Value = value.funcall("to_str", ())?;
    match RString::from_value(converted) {
        Some(string) => Ok(string),
        None => {
            let given = converted.class();
            let given = unsafe { given.name() }.into_owned();
            Err(Error::new(
                ruby.exception_type_error(),
                format!("can't convert {class} to String ({class}#to_str gives {given})"),
            ))
        }
    }
}

/// `rb_scan_args`' argument count: `rb_error_arity`'s message, which names one
/// number when the range has one (`expected 1`), and two otherwise
/// (`expected 1..3`).
fn scan_args(ruby: &Ruby, given: usize, min: usize, max: usize) -> Result<(), Error> {
    let check = if min == max {
        binding::arity(given, min)
    } else {
        binding::arity_range(given, min, max)
    };
    check.map_err(|error| binding::arg_error(ruby, error))
}

/// `true` and `false` only, as `RB_TYPE_P(v, RUBY_T_TRUE)` and its false case
/// see them; nil and everything else is `None`.
fn strict_bool(value: Value) -> Option<bool> {
    let raw = value.as_raw();
    let yes: rb_sys::VALUE = rb_sys::special_consts::Qtrue.into();
    let no: rb_sys::VALUE = rb_sys::special_consts::Qfalse.into();
    if raw == yes {
        Some(true)
    } else if raw == no {
        Some(false)
    } else {
        None
    }
}

/// `FIXNUM_P`: an immediate integer (the C++ `RB_TYPE_P(v, RUBY_T_FIXNUM)`).
fn is_fixnum(value: Value) -> bool {
    value.as_raw() & 1 == 1
}

/// Takes a string the table returned (`char *`) and frees it with the engine's
/// `freeString`.
fn take_owned(ruby: &Ruby, table: &EngineRubyModule, text: *mut c_char) -> Result<Vec<u8>, Error> {
    if text.is_null() {
        return Err(Error::new(
            ruby.exception_runtime_error(),
            "susanoo-ruby: the engine returned no string",
        ));
    }
    let bytes = unsafe { CStr::from_ptr(text) }.to_bytes().to_vec();
    unsafe { (table.free_string)(text) };
    Ok(bytes)
}

/// An owned string from the table, as Ruby's UTF-8 string.
fn owned_text(ruby: &Ruby, table: &EngineRubyModule, text: *mut c_char) -> Result<RString, Error> {
    let bytes = take_owned(ruby, table, text)?;
    Ok(utf8_str(ruby, &bytes))
}

/// The exception class an engine failure names: `failure.classIndex` is the
/// engine's `Exception::Type` (`util/exception.h`), which becomes `RGSSError`,
/// `Reset`, `PHYSFSError`, ... ([`crate::exceptions`]).
fn engine_exception(ruby: &Ruby, engine_type: c_int) -> magnus::ExceptionClass {
    crate::exceptions::engine_type_class(ruby, engine_type)
}

/// Runs a call of the table that can raise, and turns what it raised into the
/// Ruby exception the C++ would have raised (`raiseRbExc`).
fn checked(ruby: &Ruby, call: impl FnOnce(*mut RubyFailure)) -> Result<(), Error> {
    let mut failure = RubyFailure::none();
    call(&mut failure);
    failure_error(ruby, failure)
}

/// The Ruby error a call left in `failure`: nothing when it raised nothing,
/// otherwise the class the C++ `Exception` named and its message. The message
/// is freed with the engine's `freeString`, so a failure is taken once.
pub(crate) fn failure_error(ruby: &Ruby, failure: RubyFailure) -> Result<(), Error> {
    if failure.class_index == NO_FAILURE {
        return Ok(());
    }
    let table = engine(ruby)?;
    let message = if failure.message.is_null() {
        String::new()
    } else {
        let bytes = unsafe { CStr::from_ptr(failure.message) }
            .to_bytes()
            .to_vec();
        unsafe { (table.free_string)(failure.message) };
        String::from_utf8_lossy(&bytes).into_owned()
    };
    Err(Error::new(
        engine_exception(ruby, failure.class_index),
        message,
    ))
}

/// `showMsg`/`showMessageBox` for the text a method shows. The script runner
/// shows its own messages with it too ([`crate::runner`]).
pub(crate) fn show_message(ruby: &Ruby, text: &[u8]) -> Result<(), Error> {
    let table = engine(ruby)?;
    let text = c_text(text);
    unsafe { (table.show_message_box)(text.as_ptr()) };
    Ok(())
}

/// The engine's message box without a Ruby handle: the VM's own bring-up needs
/// it before the VM can be used (a rejected `ruby_options`). The same
/// `showMessageBox` call `show_message` makes; only the static table is read.
pub(crate) fn show_message_without_vm(text: &str) {
    let Some(table) = MODULE.get().copied() else {
        eprintln!("susanoo-ruby: {text}");
        return;
    };
    let Ok(text) = CString::new(text) else {
        return;
    };
    unsafe { (table.show_message_box)(text.as_ptr()) };
}

/// `Debug() << text`.
fn debug(ruby: &Ruby, text: &str) -> Result<(), Error> {
    debug_bytes(ruby, text.as_bytes())
}

/// The same for text that is not necessarily UTF-8: the runner's backtrace
/// carries the section names the Ruby strings hold, byte for byte.
pub(crate) fn debug_bytes(ruby: &Ruby, text: &[u8]) -> Result<(), Error> {
    let table = engine(ruby)?;
    let text = c_text(text);
    unsafe { (table.debug)(text.as_ptr()) };
    Ok(())
}

/// `SharedState::rgssVersion`: 1, 2 or 3. The runner picks its section-name
/// form and its `self` with it.
pub(crate) fn rgss_version(ruby: &Ruby) -> Result<i32, Error> {
    Ok(unsafe { (engine(ruby)?.rgss_version)() })
}

// --- JSON values as Ruby (`json2rb` and `rb2json`) -----------------------------

/// An owned JSON handle, released when it goes out of scope unless it was
/// handed over (`into_raw`) to a container, which keeps it.
struct Owned<'a> {
    table: &'a HostJson,
    value: JsonValue,
}

impl Owned<'_> {
    fn into_raw(mut self) -> JsonValue {
        std::mem::take(&mut self.value)
    }
}

impl Drop for Owned<'_> {
    fn drop(&mut self) {
        if self.value != 0 {
            unsafe { (self.table.release)(self.table.user, self.value) };
        }
    }
}

/// `json2rb`: a host JSON value as Ruby. Every number is a Float, as the C++
/// had it (`is_number` is true for integers too), and an object's members keep
/// the host's order (sorted keys).
fn json_to_ruby(ruby: &Ruby, table: &HostJson, value: JsonValue) -> Result<Value, Error> {
    let user = table.user;
    match unsafe { (table.kind)(user, value) } {
        JSON_NUMBER | JSON_INTEGER => {
            let number = unsafe { (table.number_value)(user, value) };
            Ok(ruby.float_from_f64(number).as_value())
        }
        JSON_STRING => {
            let mut size = 0usize;
            let text = unsafe { (table.string_value)(user, value, &mut size) };
            let bytes = if text.is_null() {
                &[][..]
            } else {
                unsafe { std::slice::from_raw_parts(text as *const u8, size) }
            };
            Ok(utf8_str(ruby, until_nul(bytes)).as_value())
        }
        JSON_BOOLEAN => Ok(ruby.into_value(unsafe { (table.boolean_value)(user, value) } != 0)),
        JSON_ARRAY => {
            let array = ruby.ary_new();
            let count = unsafe { (table.size)(user, value) };
            for index in 0..count {
                let element = unsafe { (table.element)(user, value, index) };
                array.push(json_to_ruby(ruby, table, element)?)?;
            }
            Ok(array.as_value())
        }
        JSON_OBJECT => {
            let hash = ruby.hash_new();
            let count = unsafe { (table.size)(user, value) };
            for index in 0..count {
                let mut key: *const c_char = ptr::null();
                let member = unsafe { (table.member_at)(user, value, index, &mut key) };
                let key = if key.is_null() {
                    Vec::new()
                } else {
                    unsafe { CStr::from_ptr(key) }.to_bytes().to_vec()
                };
                let converted = json_to_ruby(ruby, table, member)?;
                hash.aset(utf8_str(ruby, &key), converted)?;
            }
            Ok(hash.as_value())
        }
        _ => Ok(ruby.qnil().as_value()),
    }
}

/// `rb2json`: a Ruby value as a host JSON value. Anything but nil, Float,
/// String, true, false, Integer and Array and Hash is refused with the C++'s
/// message.
fn ruby_to_json<'a>(ruby: &Ruby, table: &'a HostJson, value: Value) -> Result<Owned<'a>, Error> {
    let user = table.user;
    let wrap = |raw| Owned { table, value: raw };
    if value.is_nil() {
        return Ok(wrap(unsafe { (table.null_value)(user) }));
    }
    if let Some(float) = magnus::Float::from_value(value) {
        return Ok(wrap(unsafe { (table.number)(user, float.to_f64()) }));
    }
    if let Some(string) = RString::from_value(value) {
        let bytes = unsafe { string.as_slice() };
        let cut = until_nul(bytes);
        return Ok(wrap(unsafe {
            (table.string)(user, cut.as_ptr() as *const c_char, cut.len())
        }));
    }
    if let Some(boolean) = strict_bool(value) {
        return Ok(wrap(unsafe { (table.boolean)(user, c_int::from(boolean)) }));
    }
    if is_fixnum(value) {
        // json::value(NUM2DBL(v)): an Integer is stored as a number.
        let integer = (value.as_raw() as i64) >> 1;
        return Ok(wrap(unsafe { (table.number)(user, integer as f64) }));
    }
    if RArray::from_value(value).is_some() {
        let array = wrap(unsafe { (table.array)(user) });
        let items: RArray = RArray::from_value(value).unwrap();
        for item in items.into_iter() {
            let converted = ruby_to_json(ruby, table, item)?;
            unsafe { (table.push)(user, array.value, converted.into_raw()) };
        }
        return Ok(array);
    }
    if value
        .funcall::<_, _, bool>("is_a?", (ruby.class_hash(),))
        .unwrap_or(false)
    {
        let object = wrap(unsafe { (table.object)(user) });
        let keys: RArray = value.funcall("keys", ())?;
        for key in keys.into_iter() {
            let key = safe_string(ruby, key)?;
            let name = c_text(unsafe { key.as_slice() });
            let member: Value = value.funcall("[]", (key,))?;
            let converted = ruby_to_json(ruby, table, member)?;
            // A key that repeats (as a C string) keeps its first value.
            let exists = unsafe { (table.member)(user, object.value, name.as_ptr(), 0) };
            if exists == 0 {
                unsafe {
                    (table.set_member)(user, object.value, name.as_ptr(), converted.into_raw())
                };
            }
        }
        return Ok(object);
    }
    let inspected: RString = value.funcall("inspect", ())?;
    Err(binding::fail(
        ruby,
        binding::Failure::Mkxp(format!(
            "Invalid value for JSON: {}",
            String::from_utf8_lossy(until_nul(unsafe { inspected.as_slice() }))
        )),
    ))
}

// --- CFG -----------------------------------------------------------------------

/// `loadUserSettings`: the user's settings file as a JSON object. A missing
/// file, or anything but an object in it, is an empty object.
fn load_user_settings(ruby: &Ruby) -> Result<Owned<'static>, Error> {
    let table = json_table(ruby)?;
    let table_engine = engine(ruby)?;
    let path = owned_text(ruby, table_engine, unsafe {
        (table_engine.user_conf_path)()
    })?;
    let file: RClass = ruby.class_object().const_get("File")?;
    let mut settings = Owned { table, value: 0 };
    if file.funcall::<_, _, bool>("exists?", (path,))? {
        let handle: Value = file.funcall("open", (path, ruby.str_new("r")))?;
        let data: RString = handle.funcall("read", ())?;
        handle.funcall::<_, _, Value>("close", ())?;
        let bytes = unsafe { data.as_slice() };
        let text = until_nul(bytes);
        let mut error: *mut c_char = ptr::null_mut();
        let parsed = unsafe {
            (table.parse)(
                table.user,
                text.as_ptr() as *const c_char,
                text.len(),
                &mut error,
            )
        };
        if parsed == 0 {
            let reason = if error.is_null() {
                String::new()
            } else {
                let text = unsafe { CStr::from_ptr(error) }.to_bytes().to_vec();
                unsafe { (table.free_string)(table.user, error) };
                String::from_utf8_lossy(&text).into_owned()
            };
            return Err(binding::fail(
                ruby,
                binding::Failure::Mkxp(format!("Failed to parse JSON: {reason}")),
            ));
        }
        settings.value = parsed;
    }
    if unsafe { (table.kind)(table.user, settings.value) } != JSON_OBJECT {
        drop(settings);
        settings = Owned {
            table,
            value: unsafe { (table.object)(table.user) },
        };
    }
    Ok(settings)
}

/// `saveUserSettings`: the settings as the file's text (two-space indent).
fn save_user_settings(ruby: &Ruby, settings: &Owned<'_>) -> Result<(), Error> {
    let table = settings.table;
    let text = unsafe { (table.stringify)(table.user, settings.value, 2) };
    if text.is_null() {
        return Err(binding::fail(
            ruby,
            binding::Failure::Mkxp("Failed to write the settings".to_string()),
        ));
    }
    let bytes = unsafe { CStr::from_ptr(text) }.to_bytes().to_vec();
    unsafe { (table.free_string)(table.user, text) };

    let path = owned_text(ruby, engine(ruby)?, unsafe {
        (engine(ruby)?.user_conf_path)()
    })?;
    let file: RClass = ruby.class_object().const_get("File")?;
    let handle: Value = file.funcall("open", (path, ruby.str_new("w")))?;
    handle.funcall::<_, _, Value>("write", (utf8_str(ruby, &bytes),))?;
    handle.funcall::<_, _, Value>("close", ())?;
    Ok(())
}

/// `CFG.[]`: the user's setting when the file has it, else the merged options'.
fn cfg_get(ruby: &Ruby, _this: Value, argv: &[Value]) -> Result<Value, Error> {
    scan_args(ruby, argv.len(), 1, 1)?;
    let name = safe_string(ruby, argv[0])?;
    let name = c_text(unsafe { name.as_slice() });
    let table = json_table(ruby)?;
    let settings = load_user_settings(ruby)?;
    let member = unsafe { (table.member)(table.user, settings.value, name.as_ptr(), 0) };
    if unsafe { (table.kind)(table.user, member) } != JSON_NULL {
        return json_to_ruby(ruby, table, member);
    }
    let table_engine = engine(ruby)?;
    let raw = Owned {
        table,
        value: unsafe { (table_engine.raw_setting)(name.as_ptr()) },
    };
    json_to_ruby(ruby, table, raw.value)
}

/// `CFG.[]=`: the member is written into the user's settings file.
fn cfg_set(ruby: &Ruby, _this: Value, argv: &[Value]) -> Result<Value, Error> {
    scan_args(ruby, argv.len(), 2, 2)?;
    let name = safe_string(ruby, argv[0])?;
    let name = c_text(unsafe { name.as_slice() });
    let table = json_table(ruby)?;
    let settings = load_user_settings(ruby)?;
    let converted = ruby_to_json(ruby, table, argv[1])?;
    unsafe {
        (table.set_member)(
            table.user,
            settings.value,
            name.as_ptr(),
            converted.into_raw(),
        )
    };
    save_user_settings(ruby, &settings)?;
    Ok(ruby.qnil().as_value())
}

/// `CFG.to_hash`: the merged options.
fn cfg_to_hash(ruby: &Ruby, _this: Value, _argv: &[Value]) -> Result<Value, Error> {
    let table = json_table(ruby)?;
    let table_engine = engine(ruby)?;
    let raw = Owned {
        table,
        value: unsafe { (table_engine.raw_settings)() },
    };
    json_to_ruby(ruby, table, raw.value)
}

// --- System --------------------------------------------------------------------

/// The unit `mkxp-z` answers time in: `SharedState::runTime` and
/// `Graphics::getDelta` are `unsigned long long` **microseconds**, and the
/// games written for it divide by a million (`Graphics.delta / 1_000_000`).
/// The host counts seconds, so the conversion belongs here, where a game can
/// see it.
const MICROSECONDS: f64 = 1_000_000.0;

/// `System.delta`: microseconds since the engine started, the unit and the
/// function `mkxp-z` defines (`binding-mri.cpp`, `mkxpDelta` ->
/// `SharedState::runTime`). The C++ checks no arguments.
fn system_delta(ruby: &Ruby, _this: Value, _argv: &[Value]) -> Result<f64, Error> {
    Ok(unsafe { (engine(ruby)?.run_time)() } * MICROSECONDS)
}

/// `System.uptime`: the same clock in seconds. `mkxp-z` has no `System.uptime`
/// of its own; Susanoo adds it because RPG Maker games ask for a wall clock
/// this way (`tests/pause` reads it as one, exactly real at 1×).
fn system_uptime(ruby: &Ruby, _this: Value, _argv: &[Value]) -> Result<f64, Error> {
    Ok(unsafe { (engine(ruby)?.run_time)() })
}

/// `System.data_directory`: the custom data path, normalised, and with the
/// separator mkxp-z ends it with.
///
/// The engine's own value is kept exactly as the host answers it (the save
/// overlay canonicalises it, `crates/susanoo-ruby/src/filesystem.rs`); what
/// Ruby reads gets one trailing `/`, because that is the contract games code
/// against: Infinite Fusion's `PokemonLoadScreen#copyKeybindings` does
/// `destPath = System.data_directory + 'keybindings.mkxp1'` and then
/// `File.copy('Data/keybindings.mkxp1', destPath)`. With `/save` as the value
/// that names `/savekeybindings.mkxp1`, a file beside the directory instead of
/// in it, and the copy fails with `No such file or directory @ rb_sysopen`.
/// The engine is where mkxp-z's `customDataPath` gets its separator (its own
/// default preference path is `/pref/mkxp-z/`), so both hosts — the
/// application's engine and the WASI guest — get it from here, and nothing
/// else about either host's paths changes.
fn system_data_directory(ruby: &Ruby, _this: Value, _argv: &[Value]) -> Result<RString, Error> {
    let table = engine(ruby)?;
    let path = unsafe { (table.data_directory)() };
    let bytes = take_owned(ruby, table, path)?;
    Ok(utf8_str(ruby, &with_trailing_separator(bytes)))
}

/// `path` with exactly one trailing `/`: unchanged when it already ends with
/// one, and unchanged when it is empty (mkxp-z with no custom data path, which
/// means the working directory — there is nothing to append a separator to).
/// Byte-for-byte otherwise: a path is not assumed to be UTF-8, and it is not
/// canonicalised (that is the host's business, not the getter's).
fn with_trailing_separator(mut path: Vec<u8>) -> Vec<u8> {
    if path.last().is_some_and(|last| *last != b'/') {
        path.push(b'/');
    }
    path
}

/// `System.set_window_title`, `System.window_title=`: the window's title, and
/// the argument is the result.
fn system_set_window_title(ruby: &Ruby, _this: Value, argv: &[Value]) -> Result<Value, Error> {
    scan_args(ruby, argv.len(), 1, 1)?;
    let title = safe_string(ruby, argv[0])?;
    let text = c_text(unsafe { title.as_slice() });
    unsafe { (engine(ruby)?.request_window_rename)(text.as_ptr()) };
    Ok(title.as_value())
}

/// `System.window_title`: the configuration's copy.
fn system_window_title(ruby: &Ruby, _this: Value, argv: &[Value]) -> Result<RString, Error> {
    scan_args(ruby, argv.len(), 0, 0)?;
    let table = engine(ruby)?;
    owned_text(ruby, table, unsafe { (table.window_title)() })
}

/// `System.show_settings`: the host's settings menu.
fn system_show_settings(ruby: &Ruby, _this: Value, _argv: &[Value]) -> Result<Value, Error> {
    unsafe { (engine(ruby)?.request_settings_menu)() };
    Ok(ruby.qnil().as_value())
}

/// `System.puts`: `Debug() << text`. The argument is read as a C string
/// (`rb_get_args`' `z`), so it stops at the first NUL.
fn system_puts(ruby: &Ruby, _this: Value, argv: &[Value]) -> Result<Value, Error> {
    // `z`: one string, no length, so the text stops at the first NUL.
    let args = binding::scan(ruby, argv, "s")?;
    let text = args.string(0).ok_or_else(|| {
        binding::arg_error(
            ruby,
            binding::ArgError::WrongNumber {
                given: argv.len(),
                min: 1,
                max: 1,
            },
        )
    })?;
    let text = c_text(unsafe { text.as_slice() });
    unsafe { (engine(ruby)?.debug)(text.as_ptr()) };
    Ok(ruby.qnil().as_value())
}

/// `System.desensitize`: the mixed-case name, as the file system answers it.
fn system_desensitize(ruby: &Ruby, _this: Value, argv: &[Value]) -> Result<RString, Error> {
    scan_args(ruby, argv.len(), 1, 1)?;
    let name = safe_string(ruby, argv[0])?;
    let name = c_text(unsafe { name.as_slice() });
    let table = engine(ruby)?;
    owned_text(ruby, table, unsafe { (table.desensitize)(name.as_ptr()) })
}

/// `System.platform`: the platform and, on Windows under Wine, what Wine runs
/// on; on macOS, Rosetta.
fn system_platform(ruby: &Ruby, _this: Value, _argv: &[Value]) -> Result<RString, Error> {
    let table = engine(ruby)?;
    // system/system.h's MKXPZ_PLATFORM_*.
    let mut platform = match unsafe { (table.platform)() } {
        0 => "Windows".to_string(),
        1 => "macOS".to_string(),
        _ => "Linux".to_string(),
    };
    if unsafe { (table.platform)() } == 1 && unsafe { (table.is_rosetta)() } != 0 {
        platform.push_str(" (Rosetta)");
    }
    if unsafe { (table.platform)() } == 0 && unsafe { (table.is_wine)() } != 0 {
        platform.push_str(" (Wine - ");
        // systemImpl::WineHostType: 1 Linux, 2 Mac.
        platform.push_str(match unsafe { (table.real_host_type)() } {
            2 => "macOS)",
            _ => "Linux)",
        });
    }
    Ok(utf8_str(ruby, platform.as_bytes()))
}

/// `System.is_mac?`.
fn system_is_mac(ruby: &Ruby, _this: Value, _argv: &[Value]) -> Result<bool, Error> {
    Ok(unsafe { (engine(ruby)?.platform)() } == 1)
}

/// `System.is_windows?`.
fn system_is_windows(ruby: &Ruby, _this: Value, _argv: &[Value]) -> Result<bool, Error> {
    Ok(unsafe { (engine(ruby)?.platform)() } == 0)
}

/// `System.is_linux?`.
fn system_is_linux(ruby: &Ruby, _this: Value, _argv: &[Value]) -> Result<bool, Error> {
    Ok(unsafe { (engine(ruby)?.platform)() } == 2)
}

/// `System.is_bsd?`.
fn system_is_bsd(ruby: &Ruby, _this: Value, _argv: &[Value]) -> Result<bool, Error> {
    Ok(unsafe { (engine(ruby)?.platform)() } == 3)
}

/// `System.is_rosetta?`.
fn system_is_rosetta(ruby: &Ruby, _this: Value, _argv: &[Value]) -> Result<bool, Error> {
    Ok(unsafe { (engine(ruby)?.is_rosetta)() } != 0)
}

/// `System.is_wine?`.
fn system_is_wine(ruby: &Ruby, _this: Value, _argv: &[Value]) -> Result<bool, Error> {
    Ok(unsafe { (engine(ruby)?.is_wine)() } != 0)
}

/// `System.is_really_mac?` and the other three: the host Wine runs on.
fn really_host(ruby: &Ruby, which: i32) -> Result<bool, Error> {
    Ok(unsafe { (engine(ruby)?.real_host_type)() } == which)
}

fn system_is_really_mac(ruby: &Ruby, _this: Value, _argv: &[Value]) -> Result<bool, Error> {
    really_host(ruby, 2)
}

fn system_is_really_linux(ruby: &Ruby, _this: Value, _argv: &[Value]) -> Result<bool, Error> {
    really_host(ruby, 1)
}

fn system_is_really_windows(ruby: &Ruby, _this: Value, _argv: &[Value]) -> Result<bool, Error> {
    really_host(ruby, 0)
}

fn system_is_really_bsd(ruby: &Ruby, _this: Value, _argv: &[Value]) -> Result<bool, Error> {
    really_host(ruby, 3)
}

/// `System.user_language`.
fn system_user_language(ruby: &Ruby, _this: Value, _argv: &[Value]) -> Result<RString, Error> {
    let table = engine(ruby)?;
    owned_text(ruby, table, unsafe { (table.system_language)() })
}

/// `System.user_name`.
fn system_user_name(ruby: &Ruby, _this: Value, _argv: &[Value]) -> Result<RString, Error> {
    let table = engine(ruby)?;
    owned_text(ruby, table, unsafe { (table.user_name)() })
}

/// `System.game_title`.
fn system_game_title(ruby: &Ruby, _this: Value, _argv: &[Value]) -> Result<RString, Error> {
    let table = engine(ruby)?;
    owned_text(ruby, table, unsafe { (table.game_title)() })
}

/// `System.power_state`: `{ seconds:, percent:, discharging: }`, the unknown
/// figures nil.
fn system_power_state(ruby: &Ruby, _this: Value, _argv: &[Value]) -> Result<RHash, Error> {
    let table = engine(ruby)?;
    let mut discharging = 0i32;
    let mut percent = -1i32;
    let mut seconds = -1i32;
    unsafe { (table.power)(&mut discharging, &mut percent, &mut seconds) };
    let hash = ruby.hash_new();
    let number = |value: i32| -> Value {
        if value > -1 {
            ruby.into_value(value)
        } else {
            ruby.qnil().as_value()
        }
    };
    hash.aset(ruby.to_symbol("seconds"), number(seconds))?;
    hash.aset(ruby.to_symbol("percent"), number(percent))?;
    hash.aset(ruby.to_symbol("discharging"), discharging != 0)?;
    Ok(hash)
}

/// `System.nproc`.
fn system_nproc(ruby: &Ruby, _this: Value, _argv: &[Value]) -> Result<i32, Error> {
    Ok(unsafe { (engine(ruby)?.cpu_count)() })
}

/// `System.memory`.
fn system_memory(ruby: &Ruby, _this: Value, _argv: &[Value]) -> Result<i32, Error> {
    Ok(unsafe { (engine(ruby)?.system_ram)() })
}

/// `System.reload_cache`.
fn system_reload_cache(ruby: &Ruby, _this: Value, _argv: &[Value]) -> Result<Value, Error> {
    unsafe { (engine(ruby)?.reload_path_cache)() };
    Ok(ruby.qnil().as_value())
}

/// `System.mount(path, mountpoint = nil, reload = true)`: the path is mounted
/// and returned.
fn system_mount(ruby: &Ruby, _this: Value, argv: &[Value]) -> Result<Value, Error> {
    scan_args(ruby, argv.len(), 1, 3)?;
    let path = safe_string(ruby, argv[0])?;
    let path_c = c_text(unsafe { path.as_slice() });
    let point = match argv.get(1) {
        Some(value) if !value.is_nil() => {
            let point = safe_string(ruby, *value)?;
            Some(c_text(unsafe { point.as_slice() }))
        }
        _ => None,
    };
    let reload = match argv.get(2) {
        Some(value) if !value.is_nil() => binding::bool_value(ruby, *value)?,
        _ => true,
    };
    let table = engine(ruby)?;
    let point_ptr = point.as_ref().map_or(ptr::null(), |point| point.as_ptr());
    checked(ruby, |failure| unsafe {
        (table.mount)(path_c.as_ptr(), point_ptr, c_int::from(reload), failure)
    })?;
    Ok(path.as_value())
}

/// `System.unmount(path, reload = true)`: the path is unmounted and returned.
fn system_unmount(ruby: &Ruby, _this: Value, argv: &[Value]) -> Result<Value, Error> {
    scan_args(ruby, argv.len(), 1, 2)?;
    let path = safe_string(ruby, argv[0])?;
    let path_c = c_text(unsafe { path.as_slice() });
    let reload = match argv.get(1) {
        Some(value) if !value.is_nil() => binding::bool_value(ruby, *value)?,
        _ => true,
    };
    let table = engine(ruby)?;
    checked(ruby, |failure| unsafe {
        (table.unmount)(path_c.as_ptr(), c_int::from(reload), failure)
    })?;
    Ok(path.as_value())
}

/// `System.file_exist?`.
fn system_file_exists(ruby: &Ruby, _this: Value, argv: &[Value]) -> Result<bool, Error> {
    scan_args(ruby, argv.len(), 1, 1)?;
    let name = safe_string(ruby, argv[0])?;
    let name = c_text(unsafe { name.as_slice() });
    Ok(unsafe { (engine(ruby)?.file_exists)(name.as_ptr()) } != 0)
}

/// `System.launch(command, args = nil)`: the platform's opener, which ignores
/// the arguments (and says so when they are given).
fn system_launch(ruby: &Ruby, _this: Value, argv: &[Value]) -> Result<Value, Error> {
    scan_args(ruby, argv.len(), 1, 2)?;
    let name = safe_string(ruby, argv[0])?;
    let name_bytes = c_bytes(name);
    let mut command = b"xdg-open \"".to_vec();
    command.extend_from_slice(&name_bytes);
    command.push(b'"');
    if argv.get(1).is_some_and(|args| !args.is_nil()) {
        debug(
            ruby,
            &format!(
                "{} : Arguments are not supported with xdg-open. Ignoring.",
                String::from_utf8_lossy(&command)
            ),
        )?;
    }
    let status = unsafe { (engine(ruby)?.launch)(c_text(&command).as_ptr()) };
    if status != 0 {
        return Err(binding::fail(
            ruby,
            binding::Failure::Mkxp(format!(
                "Failed to launch \"{}\"",
                String::from_utf8_lossy(&name_bytes)
            )),
        ));
    }
    Ok(ruby.qnil().as_value())
}

/// `System.default_font_family=`.
fn system_set_default_font_family(
    ruby: &Ruby,
    _this: Value,
    argv: &[Value],
) -> Result<Value, Error> {
    scan_args(ruby, argv.len(), 1, 1)?;
    let family = safe_string(ruby, argv[0])?;
    let family = c_text(unsafe { family.as_slice() });
    unsafe { (engine(ruby)?.set_default_font_family)(family.as_ptr()) };
    Ok(ruby.qnil().as_value())
}

/// `System.parse_csv`: the host parses the table, which comes back as an array
/// of rows of cell strings. The text stops at the first NUL, as the C++ read it
/// through a string stream.
fn system_parse_csv(ruby: &Ruby, _this: Value, argv: &[Value]) -> Result<Value, Error> {
    scan_args(ruby, argv.len(), 1, 1)?;
    let text = safe_string(ruby, argv[0])?;
    let text = c_text(unsafe { text.as_slice() });
    let table = csv_table(ruby)?;
    let user = table.user;
    let mut parsed = CsvTable {
        rows: 0,
        cols: 0,
        offsets: ptr::null(),
        lengths: ptr::null(),
        cells: ptr::null(),
    };
    let mut error: *mut c_char = ptr::null_mut();
    let parsed_ok = unsafe {
        (table.parse)(
            user,
            text.as_ptr(),
            text.as_bytes().len(),
            &mut parsed,
            &mut error,
        )
    };
    if parsed_ok == 0 {
        let reason = if error.is_null() {
            "unreadable table".to_string()
        } else {
            let bytes = unsafe { CStr::from_ptr(error) }.to_bytes().to_vec();
            unsafe { (table.free_string)(user, error) };
            String::from_utf8_lossy(&bytes).into_owned()
        };
        return Err(binding::fail(
            ruby,
            binding::Failure::Mkxp(format!("Failed to parse CSV: {reason}")),
        ));
    }

    let rows = ruby.ary_new_capa(parsed.rows as usize);
    for row_index in 0..parsed.rows {
        let row = ruby.ary_new_capa(parsed.cols as usize);
        for column in 0..parsed.cols {
            let index = (row_index as usize) * (parsed.cols as usize) + (column as usize);
            let offset = unsafe { *parsed.offsets.add(index) } as usize;
            let length = unsafe { *parsed.lengths.add(index) } as usize;
            let cell = unsafe {
                std::slice::from_raw_parts(parsed.cells.add(offset) as *const u8, length)
            };
            row.push(utf8_str(ruby, cell))?;
        }
        rows.push(row)?;
    }
    unsafe { (table.free)(user, &mut parsed) };
    Ok(rows.as_value())
}

// --- String#to_utf8 and String#to_utf8! ---------------------------------------

/// The text as UTF-8: the host guesses the encoding and converts. What the C++
/// `Encoding::convertString` answers, errors included.
fn to_utf8_bytes(ruby: &Ruby, bytes: &[u8]) -> Result<Vec<u8>, Error> {
    let table = encoding_table(ruby)?;
    let mut out: *mut u8 = ptr::null_mut();
    let mut size = 0usize;
    let status = unsafe {
        (table.to_utf8)(
            bytes.as_ptr(),
            bytes.len(),
            ptr::null(),
            &mut out,
            &mut size,
        )
    };
    if status != 0 {
        return Err(binding::fail(
            ruby,
            binding::Failure::Mkxp("Could not detect string encoding".to_string()),
        ));
    }
    let converted = if out.is_null() {
        Vec::new()
    } else {
        unsafe { std::slice::from_raw_parts(out, size) }.to_vec()
    };
    unsafe { (table.release)(out, size) };
    Ok(converted)
}

/// `String#to_utf8`: a new UTF-8 string; an unconvertible one is empty, as the
/// host converts what it can.
fn string_to_utf8(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<RString, Error> {
    scan_args(ruby, argv.len(), 0, 0)?;
    let string = RString::from_value(this).ok_or_else(|| {
        binding::arg_error(
            ruby,
            binding::ArgError::WrongType {
                position: 0,
                expected: "string",
            },
        )
    })?;
    let converted = to_utf8_bytes(ruby, unsafe { string.as_slice() })?;
    Ok(utf8_str(ruby, &converted))
}

/// `String#to_utf8!`: the receiver becomes the converted text, tagged UTF-8.
fn string_to_utf8_bang(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    scan_args(ruby, argv.len(), 0, 0)?;
    let string = RString::from_value(this).ok_or_else(|| {
        binding::arg_error(
            ruby,
            binding::ArgError::WrongType {
                position: 0,
                expected: "string",
            },
        )
    })?;
    let converted = to_utf8_bytes(ruby, unsafe { string.as_slice() })?;
    // rb_str_resize and a copy of the converted text, then force_encoding(UTF-8).
    string.funcall::<_, _, Value>("replace", (utf8_str(ruby, &converted),))?;
    string.funcall::<_, _, Value>("force_encoding", (ruby.utf8_encoding(),))?;
    Ok(this)
}

// --- Kernel --------------------------------------------------------------------

/// `printP`: what `print`, `p`, `msgbox` and `msgbox_p` show. `method` is
/// `to_s` or `inspect`; `separator` is appended after every argument, the last
/// included (the C++ tested `i < argc` after incrementing nothing).
fn print_message(
    _ruby: &Ruby,
    argv: &[Value],
    method: &str,
    separator: &str,
) -> Result<Vec<u8>, Error> {
    let mut shown = Vec::new();
    for value in argv {
        let text: RString = value.funcall(method, ())?;
        shown.extend_from_slice(unsafe { text.as_slice() });
        shown.extend_from_slice(separator.as_bytes());
    }
    // showMsg(RSTRING_PTR(dispString)): a C string, so it stops at the first NUL.
    Ok(until_nul(&shown).to_vec())
}

/// What `print`, `p`, `msgbox` and `msgbox_p` do after showing the text.
fn after_print(ruby: &Ruby) -> Result<Value, Error> {
    let table = engine(ruby)?;
    checked(ruby, |failure| unsafe { (table.check_shutdown)(failure) })?;
    checked(ruby, |failure| unsafe { (table.check_reset)(failure) })?;
    Ok(ruby.qnil().as_value())
}

/// `print` (`msgbox`): `to_s` of every argument, concatenated.
fn kernel_print(ruby: &Ruby, _this: Value, argv: &[Value]) -> Result<Value, Error> {
    let shown = print_message(ruby, argv, "to_s", "")?;
    show_message(ruby, &shown)?;
    after_print(ruby)
}

/// `p` (`msgbox_p`): `inspect` of every argument, each followed by a newline.
fn kernel_p(ruby: &Ruby, _this: Value, argv: &[Value]) -> Result<Value, Error> {
    let shown = print_message(ruby, argv, "inspect", "\n")?;
    show_message(ruby, &shown)?;
    after_print(ruby)
}

/// `Kernel#caller` (RGSS1 and 2): Ruby's, without the entries RMXP does not
/// show, and with `:in '<main>'` blanked from the last one.
fn kernel_caller(ruby: &Ruby, _this: Value, _argv: &[Value]) -> Result<Value, Error> {
    let kernel: RModule = ruby.class_object().const_get("Kernel")?;
    let trace: Value = kernel.funcall("_mkxp_kernel_caller_alias", ())?;
    let Some(array) = RArray::from_value(trace) else {
        return Ok(trace);
    };
    let length = array.len();
    if length < 2 {
        return Ok(trace);
    }
    // Remove the useless "ruby:1:in 'eval'", and the trace of this helper.
    let _last: Value = array.pop()?;
    let _first: Value = array.shift()?;
    let remaining = length - 2;
    if remaining == 0 {
        return Ok(trace);
    }
    let last: Value = array.entry((remaining - 1) as isize)?;
    last.funcall::<_, _, Value>("gsub!", (":in `<main>'", ""))?;
    Ok(trace)
}

/// `rgss_main`: the configuration's postload scripts, then the block, again and
/// again while it raises the engine's `Reset`.
fn kernel_rgss_main(ruby: &Ruby, _this: Value, _argv: &[Value]) -> Result<Value, Error> {
    let table = engine(ruby)?;
    let block = ruby.block_proc()?;
    unsafe { (table.run_postload_scripts)() };
    let reset = unsafe { Value::from_raw(crate::exceptions::raw(crate::exceptions::RESET)) };
    loop {
        match block.funcall::<_, _, Value>("call", ()) {
            Ok(_) => break,
            Err(error) => {
                let Some(raised) = error.value() else {
                    return Err(error);
                };
                if raised.class().as_raw() != reset.as_raw() {
                    return Err(error);
                }
                // processReset(true): Audio.__reset__; Graphics.__reset__;
                ruby.eval::<Value>("Audio.__reset__; Graphics.__reset__;")?;
            }
        }
    }
    Ok(ruby.qnil().as_value())
}

/// `rgss_stop`: frames until the host stops the game (which raises).
fn kernel_rgss_stop(ruby: &Ruby, _this: Value, _argv: &[Value]) -> Result<Value, Error> {
    let table = engine(ruby)?;
    loop {
        checked(ruby, |failure| unsafe { (table.graphics_update)(failure) })?;
    }
}

// --- defining it ----------------------------------------------------------------

/// `System` and every module function the C++ gave it.
fn define_system(ruby: &Ruby) -> Result<(), Error> {
    let system = ruby.define_module("System")?;
    system.define_module_function("delta", method!(system_delta, -1))?;
    system.define_module_function("uptime", method!(system_uptime, -1))?;
    system.define_module_function("data_directory", method!(system_data_directory, -1))?;
    system.define_module_function("set_window_title", method!(system_set_window_title, -1))?;
    system.define_module_function("window_title", method!(system_window_title, -1))?;
    system.define_module_function("window_title=", method!(system_set_window_title, -1))?;
    system.define_module_function("show_settings", method!(system_show_settings, -1))?;
    system.define_module_function("puts", method!(system_puts, -1))?;
    system.define_module_function("desensitize", method!(system_desensitize, -1))?;
    system.define_module_function("platform", method!(system_platform, -1))?;
    system.define_module_function("is_mac?", method!(system_is_mac, -1))?;
    system.define_module_function("is_rosetta?", method!(system_is_rosetta, -1))?;
    system.define_module_function("is_linux?", method!(system_is_linux, -1))?;
    system.define_module_function("is_windows?", method!(system_is_windows, -1))?;
    system.define_module_function("is_wine?", method!(system_is_wine, -1))?;
    system.define_module_function("is_bsd?", method!(system_is_bsd, -1))?;
    system.define_module_function("is_really_mac?", method!(system_is_really_mac, -1))?;
    system.define_module_function("is_really_linux?", method!(system_is_really_linux, -1))?;
    system.define_module_function("is_really_windows?", method!(system_is_really_windows, -1))?;
    system.define_module_function("is_really_bsd?", method!(system_is_really_bsd, -1))?;
    system.define_module_function("user_language", method!(system_user_language, -1))?;
    system.define_module_function("user_name", method!(system_user_name, -1))?;
    system.define_module_function("game_title", method!(system_game_title, -1))?;
    system.define_module_function("power_state", method!(system_power_state, -1))?;
    system.define_module_function("nproc", method!(system_nproc, -1))?;
    system.define_module_function("memory", method!(system_memory, -1))?;
    system.define_module_function("reload_cache", method!(system_reload_cache, -1))?;
    system.define_module_function("mount", method!(system_mount, -1))?;
    system.define_module_function("unmount", method!(system_unmount, -1))?;
    system.define_module_function("file_exist?", method!(system_file_exists, -1))?;
    system.define_module_function("launch", method!(system_launch, -1))?;
    system.define_module_function(
        "default_font_family=",
        method!(system_set_default_font_family, -1),
    )?;
    system.define_module_function("parse_csv", method!(system_parse_csv, -1))?;

    // System::VERSION: "VERSION/git hash", frozen.
    let version = unsafe { CStr::from_ptr((engine(ruby)?.version)()) }.to_bytes();
    let version = utf8_str(ruby, version);
    version.freeze();
    system.const_set("VERSION", version)?;
    Ok(())
}

/// `CFG`: the merged options, and the user's overrides.
fn define_cfg(ruby: &Ruby) -> Result<(), Error> {
    let cfg = ruby.define_module("CFG")?;
    cfg.define_module_function("[]", method!(cfg_get, -1))?;
    cfg.define_module_function("[]=", method!(cfg_set, -1))?;
    cfg.define_module_function("to_hash", method!(cfg_to_hash, -1))?;
    Ok(())
}

/// The `Kernel` methods and `String#to_utf8`, by RGSS version, as the C++ chose
/// them: RGSS1 and 2 get `print`, `p` and their `caller`; RGSS3 gets
/// `rgss_main`, `rgss_stop`, `msgbox`, `msgbox_p` and `RGSS_VERSION`.
fn define_kernel(ruby: &Ruby, version: i32) -> Result<(), Error> {
    let kernel: RModule = ruby.class_object().const_get("Kernel")?;
    let string = ruby.class_string();
    string.define_method("to_utf8", method!(string_to_utf8, -1))?;
    string.define_method("to_utf8!", method!(string_to_utf8_bang, -1))?;

    if version >= 3 {
        kernel.define_module_function("rgss_main", method!(kernel_rgss_main, -1))?;
        kernel.define_module_function("rgss_stop", method!(kernel_rgss_stop, -1))?;
        kernel.define_module_function("msgbox", method!(kernel_print, -1))?;
        kernel.define_module_function("msgbox_p", method!(kernel_p, -1))?;
        ruby.define_global_const("RGSS_VERSION", "3.0.1")?;
    } else {
        kernel.define_module_function("print", method!(kernel_print, -1))?;
        kernel.define_module_function("p", method!(kernel_p, -1))?;
        let singleton = kernel.singleton_class()?;
        singleton.define_alias("_mkxp_kernel_caller_alias", "caller")?;
        kernel.define_module_function("caller", method!(kernel_caller, -1))?;
    }
    Ok(())
}

/// The engine's `module RPG` source for the running RGSS version, evaluated
/// exactly as the C++ evaluated it (`rb_eval_string`).
fn eval_rpg_module(ruby: &Ruby) -> Result<(), Error> {
    let table = engine(ruby)?;
    let mut length = 0usize;
    let source = unsafe { (table.rpg_module)(&mut length) };
    if source.is_null() || length == 0 {
        return Ok(());
    }
    let bytes = unsafe { std::slice::from_raw_parts(source as *const u8, length) };
    let text = String::from_utf8_lossy(bytes).into_owned();
    ruby.eval::<Value>(&text)?;
    Ok(())
}

/// The globals: `MKXP`, `DEBUG` (RGSS1) or `TEST` (RGSS2 and up), `BTEST`.
fn define_globals(ruby: &Ruby, version: i32) -> Result<(), Error> {
    let table = engine(ruby)?;
    let mut debug_mode = 0i32;
    let mut battle_test = 0i32;
    unsafe { (table.editor_flags)(&mut debug_mode, &mut battle_test) };
    let set = |name: &CStr, value: Value| {
        // rb_gv_set: a global assignment, which cannot raise.
        unsafe { rb_sys::rb_gv_set(name.as_ptr(), value.as_raw()) };
    };
    set(c"MKXP", ruby.into_value(true));
    if version == 1 {
        set(c"DEBUG", ruby.into_value(debug_mode != 0));
    } else {
        set(c"TEST", ruby.into_value(debug_mode != 0));
    }
    set(c"BTEST", ruby.into_value(battle_test != 0));
    Ok(())
}

/// zlib, when Ruby has it: `require('zlib') if !Kernel.const_defined?(:Zlib)`.
fn load_zlib(ruby: &Ruby) -> Result<(), Error> {
    if ruby
        .eval::<Value>("require('zlib') if !Kernel.const_defined?(:Zlib)")
        .is_err()
    {
        let extension = if unsafe { (engine(ruby)?.platform)() } == 1 {
            "zlib.bundle"
        } else {
            "zlib.so"
        };
        debug(
            ruby,
            &format!(
                "Could not load Zlib. If this is important, make sure Ruby was built with \
                 static extensions, or that {extension} is present and reachable by Ruby's \
                 loadpath."
            ),
        )?;
    }
    Ok(())
}

/// Defines the engine's own modules into the running VM, in the order the C++
/// defined them: the `Kernel` methods, `module RPG`, `System`, `String#to_utf8`,
/// `CFG`, the globals and zlib. The engine calls this after its own classes, so
/// a class of this crate may replace one of the engine's.
pub fn define(ruby: &Ruby) -> Result<(), Error> {
    let version = unsafe { (engine(ruby)?.rgss_version)() };
    define_kernel(ruby, version)?;
    eval_rpg_module(ruby)?;
    define_system(ruby)?;
    define_cfg(ruby)?;
    define_globals(ruby, version)?;
    load_zlib(ruby)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strings_are_cut_at_the_first_nul() {
        assert_eq!(until_nul(b"abc\0def"), b"abc");
        assert_eq!(until_nul(b"abc"), b"abc");
        assert_eq!(until_nul(b""), b"");
        assert_eq!(until_nul(b"\0x"), b"");
    }

    #[test]
    fn the_json_type_numbers_are_the_headers() {
        assert_eq!(
            [
                JSON_NULL,
                JSON_BOOLEAN,
                JSON_NUMBER,
                JSON_STRING,
                JSON_ARRAY,
                JSON_OBJECT,
                JSON_INTEGER
            ],
            [0, 1, 2, 3, 4, 5, 6]
        );
    }

    /// `System.data_directory` ends with exactly one separator, which is what
    /// games append a bare file name onto (Infinite Fusion's
    /// `System.data_directory + 'keybindings.mkxp1'`). An empty path has nothing
    /// to separate and is left alone, and the bytes are otherwise untouched.
    #[test]
    fn the_data_directory_ends_with_one_separator() {
        assert_eq!(with_trailing_separator(b"/save".to_vec()), b"/save/");
        assert_eq!(with_trailing_separator(b"/save/".to_vec()), b"/save/");
        assert_eq!(
            with_trailing_separator(b"/data/user/0/app/saves/Gra-1a2b3c4d".to_vec()),
            b"/data/user/0/app/saves/Gra-1a2b3c4d/"
        );
        // A second pass changes nothing (the getter cannot double it).
        let once = with_trailing_separator(b"/save".to_vec());
        assert_eq!(with_trailing_separator(once.clone()), once);
        // The root is already separated; an empty path means "the working
        // directory" and is not turned into "/".
        assert_eq!(with_trailing_separator(b"/".to_vec()), b"/");
        assert_eq!(with_trailing_separator(Vec::new()), Vec::<u8>::new());
        // Not a UTF-8 string's business: the bytes are the path.
        assert_eq!(
            with_trailing_separator(vec![b'/', 0xFF, 0xFE]),
            vec![b'/', 0xFF, 0xFE, b'/']
        );
    }

    /// `MkxpzRubyFailure::classIndex` is not an `RbException` index: it is the
    /// engine's `Exception::Type`, and `-1` says "nothing raised". A failure
    /// that names no type is a `RuntimeError`, never a read past the table.
    #[test]
    fn the_failure_index_is_the_engines_exception_type() {
        use crate::exceptions;
        assert_eq!(NO_FAILURE, -1);
        assert_eq!(exceptions::ENGINE_RGSS_ERROR, 0);
        assert_eq!(exceptions::ENGINE_RESET, 1);
        assert_eq!(exceptions::ENGINE_SYSTEM_EXIT, 6);
        assert_eq!(exceptions::ENGINE_MKXP_ERROR, 10);
        assert_ne!(NO_FAILURE, exceptions::ENGINE_RGSS_ERROR);
    }
}
