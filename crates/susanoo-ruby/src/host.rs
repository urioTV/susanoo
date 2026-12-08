//! The host's tables the Ruby classes of wave 7 use: the game files
//! (`MkxpzHostVfs`), HTTP (`MkxpzHostHttp`) and JSON5 (`MkxpzHostJson`), and the
//! engine's way to open a game file, normalised as `FileSystem::openReadRaw`
//! does it.
//!
//! The host gives that table to [`install`] once, before the classes exist
//! (`crates/susanoo-app/src/ruby_host.rs`, which used to be the engine's C++
//! `mkxpz_engine_ruby_host()`). The structs below mirror the C structs of
//! the old host ABI and the old host ABI field for field, in order: the
//! layout is the ABI.
//!
//! Also here: [`without_gvl`] (the `rb_thread_call_without_gvl` the C++ used
//! around host reads and requests) and [`until_nul`], because the C++ passed Ruby
//! strings to the host as C strings, so every name and body was cut at its first
//! NUL byte.

use std::ffi::{CStr, c_char, c_double, c_int, c_void};
use std::panic::{self, AssertUnwindSafe};
use std::ptr;
use std::sync::OnceLock;

use magnus::{Error, Ruby};

use crate::binding::{Failure, fail};

/// `MkxpzEngineRubyHost` (`runtime/mkxp-z/src/susanoo-host-ruby-host.h`): the
/// host's tables and the engine's game-file open. Append only.
#[repr(C)]
pub struct EngineRubyHost {
    /// The host's file table, or NULL.
    pub vfs: unsafe extern "C" fn() -> *const HostVfs,
    /// The host's HTTP table, or NULL.
    pub http: unsafe extern "C" fn() -> *const HostHttp,
    /// The host's JSON table, or NULL.
    pub json: unsafe extern "C" fn() -> *const HostJson,
    /// Opens a game file for reading, normalised as `openReadRaw` does; the
    /// host's handle, or NULL.
    pub open_read: unsafe extern "C" fn(*const c_char) -> *mut c_void,
}

static HOST: OnceLock<&'static EngineRubyHost> = OnceLock::new();

/// Hands the engine's table to the Rust classes. The first table is kept.
pub fn install(table: &'static EngineRubyHost) {
    let _ = HOST.set(table);
}

/// The installed table, or `None` before [`install`].
pub fn try_engine() -> Option<&'static EngineRubyHost> {
    HOST.get().copied()
}

/// The host's file table, or `None` when there is no host file system.
pub fn try_vfs() -> Option<&'static HostVfs> {
    let table = unsafe { (try_engine()?.vfs)() };
    if table.is_null() {
        return None;
    }
    // SAFETY: the engine's table is installed for the process and its VFS is a
    // static of the host.
    Some(unsafe { &*table })
}

/// The installed table, or a Ruby error when the host did not install one.
pub fn engine(ruby: &Ruby) -> Result<&'static EngineRubyHost, Error> {
    HOST.get().copied().ok_or_else(|| {
        Error::new(
            ruby.exception_runtime_error(),
            "susanoo-ruby: the engine's host tables were not installed",
        )
    })
}

/// The host's file table; a RuntimeError when there is no host file system.
pub fn vfs(ruby: &Ruby) -> Result<&'static HostVfs, Error> {
    let table = unsafe { (engine(ruby)?.vfs)() };
    if table.is_null() {
        return Err(Error::new(
            ruby.exception_runtime_error(),
            "the engine has no host file system",
        ));
    }
    Ok(unsafe { &*table })
}

/// The bytes up to the first NUL, as a C string gives them.
pub fn until_nul(bytes: &[u8]) -> &[u8] {
    match bytes.iter().position(|&b| b == 0) {
        Some(end) => &bytes[..end],
        None => bytes,
    }
}

/// Runs `work` with the GVL released (`rb_thread_call_without_gvl`) and gives
/// its result back. `work` must not touch Ruby. `None` when it panicked: a panic
/// must not unwind through the C frames of Ruby.
pub fn without_gvl<F, T>(work: F) -> Option<T>
where
    F: FnOnce() -> T,
{
    struct Job<F, T> {
        work: Option<F>,
        out: Option<T>,
    }

    unsafe extern "C" fn run<F: FnOnce() -> T, T>(data: *mut c_void) -> *mut c_void {
        // SAFETY: `data` is the `Job` below, alive until the call returns.
        let job = unsafe { &mut *(data as *mut Job<F, T>) };
        if let Some(work) = job.work.take() {
            job.out = panic::catch_unwind(AssertUnwindSafe(work)).ok();
        }
        ptr::null_mut()
    }

    let mut job = Job {
        work: Some(work),
        out: None,
    };
    // SAFETY: the callback only runs `work` on this thread while `job` lives,
    // and touches no Ruby object.
    unsafe {
        rb_sys::rb_thread_call_without_gvl(
            Some(run::<F, T>),
            &mut job as *mut Job<F, T> as *mut c_void,
            None,
            ptr::null_mut(),
        );
    }
    job.out
}

/// The text of a host error (`char *`), copied; `None` for NULL.
///
/// # Safety
/// `text` must be NULL or a NUL-terminated string the host keeps alive.
pub unsafe fn c_text(text: *const c_char) -> Option<Vec<u8>> {
    if text.is_null() {
        None
    } else {
        // SAFETY: as documented.
        Some(unsafe { CStr::from_ptr(text) }.to_bytes().to_vec())
    }
}

// --- MkxpzHostVfs (the old host ABI) --------------------------------------------

/// `MkxpzHostVfs`. Only `read`, `seek`, `tell`, `length` and `close` are called
/// here; the rest is mirrored so the offsets are right.
#[repr(C)]
pub struct HostVfs {
    pub reset: unsafe extern "C" fn(c_int),
    pub mount: unsafe extern "C" fn(*const c_char, *const c_char) -> c_int,
    pub unmount: unsafe extern "C" fn(*const c_char) -> c_int,
    pub search_path:
        unsafe extern "C" fn(*mut c_void, unsafe extern "C" fn(*mut c_void, *const u8, usize)),
    pub stat: unsafe extern "C" fn(*const c_char) -> c_int,
    pub list: unsafe extern "C" fn(
        *const c_char,
        *mut c_void,
        unsafe extern "C" fn(*mut c_void, *const u8, usize),
    ) -> c_int,
    pub open: unsafe extern "C" fn(*const c_char, *mut c_int) -> *mut c_void,
    pub read: unsafe extern "C" fn(*mut c_void, *mut u8, u64) -> i64,
    pub seek: unsafe extern "C" fn(*mut c_void, u64) -> c_int,
    pub tell: unsafe extern "C" fn(*mut c_void) -> i64,
    pub length: unsafe extern "C" fn(*mut c_void) -> i64,
    pub close: unsafe extern "C" fn(*mut c_void),
}

// --- MkxpzHostHttp (the old host ABI) -------------------------------------------

/// `MkxpzHttpPair`.
#[repr(C)]
pub struct HttpPair {
    pub key: *const c_char,
    pub value: *const c_char,
}

/// `MkxpzHttpResponse`.
#[repr(C)]
pub struct HttpResponse {
    pub error: *const c_char,
    pub status: c_int,
    pub body: *const u8,
    pub body_length: usize,
    pub headers: *const HttpPair,
    pub header_count: usize,
    pub owner: *mut c_void,
}

/// `MkxpzHostHttp`.
#[repr(C)]
pub struct HostHttp {
    pub request: unsafe extern "C" fn(
        *const c_char,
        *const c_char,
        c_int,
        *const HttpPair,
        usize,
        *const HttpPair,
        usize,
        *const u8,
        usize,
        *const c_char,
        *mut HttpResponse,
    ),
    pub release: unsafe extern "C" fn(*mut HttpResponse),
}

// --- MkxpzHostJson (susanoo-host-json.h) --------------------------------------

/// `MkxpzJsonValue`: a handle in the host's store; 0 when there is none.
pub type JsonValue = u64;

/// `MKXPZ_JSON_*`: the value's type.
pub const JSON_NULL: c_int = 0;
pub const JSON_BOOLEAN: c_int = 1;
pub const JSON_NUMBER: c_int = 2;
pub const JSON_STRING: c_int = 3;
pub const JSON_ARRAY: c_int = 4;
pub const JSON_OBJECT: c_int = 5;
pub const JSON_INTEGER: c_int = 6;

/// `MkxpzHostJson`, in the header's order.
#[repr(C)]
pub struct HostJson {
    pub parse:
        unsafe extern "C" fn(*mut c_void, *const c_char, usize, *mut *mut c_char) -> JsonValue,
    pub null_value: unsafe extern "C" fn(*mut c_void) -> JsonValue,
    pub boolean: unsafe extern "C" fn(*mut c_void, c_int) -> JsonValue,
    pub number: unsafe extern "C" fn(*mut c_void, c_double) -> JsonValue,
    pub integer: unsafe extern "C" fn(*mut c_void, i32) -> JsonValue,
    pub string: unsafe extern "C" fn(*mut c_void, *const c_char, usize) -> JsonValue,
    pub array: unsafe extern "C" fn(*mut c_void) -> JsonValue,
    pub object: unsafe extern "C" fn(*mut c_void) -> JsonValue,
    pub release: unsafe extern "C" fn(*mut c_void, JsonValue),
    pub duplicate: unsafe extern "C" fn(*mut c_void, JsonValue) -> JsonValue,
    pub kind: unsafe extern "C" fn(*mut c_void, JsonValue) -> c_int,
    pub boolean_value: unsafe extern "C" fn(*mut c_void, JsonValue) -> c_int,
    pub number_value: unsafe extern "C" fn(*mut c_void, JsonValue) -> c_double,
    pub integer_value: unsafe extern "C" fn(*mut c_void, JsonValue) -> i32,
    pub string_value: unsafe extern "C" fn(*mut c_void, JsonValue, *mut usize) -> *const c_char,
    pub size: unsafe extern "C" fn(*mut c_void, JsonValue) -> c_int,
    pub member: unsafe extern "C" fn(*mut c_void, JsonValue, *const c_char, c_int) -> JsonValue,
    pub set_member: unsafe extern "C" fn(*mut c_void, JsonValue, *const c_char, JsonValue),
    pub member_at:
        unsafe extern "C" fn(*mut c_void, JsonValue, c_int, *mut *const c_char) -> JsonValue,
    pub element: unsafe extern "C" fn(*mut c_void, JsonValue, c_int) -> JsonValue,
    pub set_element: unsafe extern "C" fn(*mut c_void, JsonValue, c_int, JsonValue),
    pub push: unsafe extern "C" fn(*mut c_void, JsonValue, JsonValue),
    pub merge: unsafe extern "C" fn(*mut c_void, JsonValue, JsonValue) -> *mut c_char,
    pub stringify: unsafe extern "C" fn(*mut c_void, JsonValue, c_int) -> *mut c_char,
    pub free_string: unsafe extern "C" fn(*mut c_void, *mut c_char),
    pub user: *mut c_void,
}

/// Raises a Ruby `MKXPError` with `message` (the C++ `Exception(MKXPError, ...)`).
pub fn mkxp_error(ruby: &Ruby, message: impl Into<String>) -> Error {
    fail(ruby, Failure::Mkxp(message.into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_cut_at_the_first_nul() {
        assert_eq!(until_nul(b"abc\0def"), b"abc");
        assert_eq!(until_nul(b"abc"), b"abc");
        assert_eq!(until_nul(b""), b"");
        assert_eq!(until_nul(b"\0x"), b"");
    }

    #[test]
    fn json_type_numbers_are_the_headers() {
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
}
