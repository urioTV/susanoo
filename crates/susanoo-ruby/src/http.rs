//! `HTTPLite` (`get`, `post`, `post_body`) and `HTTPLite::JSON` (`parse`,
//! `stringify`): the methods of `runtime/mkxp-z/binding/http-binding.cpp`,
//! written in Rust. The requests are the host's (`MkxpzHostHttp`, through
//! `host::EngineRubyHost::http`); the JSON is the host's (`MkxpzHostJson`).
//!
//! Behaviour kept from the C++:
//! - Every string the host sees is cut at its first NUL byte (the C++ passed
//!   `char *`): the URL, header names and values, the form, the body of
//!   `post_body`, its content type, and the JSON text.
//! - `get` and `post` follow redirects only when the caller says so: the
//!   missing `redirect` argument is `nil`, which is false. `post_body` always
//!   follows redirects (the C++ constructor's default).
//! - The arguments are checked in the C++ order: the count (`rb_scan_args`),
//!   the URL, the redirect flag, the headers, then the post data.
//! - A response is `{status:, body:, headers:}`; the body is UTF-8 when the
//!   `Content-Type` header names a text type, binary otherwise.
//! - A failure is the host's message (`Failed to METHOD URL (reason)`), raised
//!   as `MKXPError`; with no host HTTP at all, `Failed to METHOD URL (no HTTP)`.
//! - The request runs with the GVL released, as the C++ did. The Ruby objects
//!   are built after it returns (the C++ built them inside the released region).

use std::ffi::{CString, c_int};

use magnus::rb_sys::AsRawValue;
use magnus::{
    Error, Module, RArray, RHash, RModule, RString, Ruby, TryConvert, Value, function, prelude::*,
};
use rb_sys::VALUE;

use crate::binding::{self, Kind};
use crate::host::{
    self, HostHttp, HostJson, HttpPair, HttpResponse, JSON_ARRAY, JSON_BOOLEAN, JSON_INTEGER,
    JSON_NUMBER, JSON_OBJECT, JSON_STRING, JsonValue, until_nul,
};

/// The content types whose body is UTF-8 (`getResponseBody`).
const TEXT_TYPES: [&[u8]; 9] = [
    b"text/plain",
    b"application/json",
    b"application/xml",
    b"text/html",
    b"text/css",
    b"text/javascript",
    b"application/x-sh",
    b"image/svg+xml",
    b"application/x-httpd-php",
];

/// Whether a response with this `Content-Type` has a UTF-8 body.
pub fn body_is_text(content_type: Option<&[u8]>) -> bool {
    match content_type {
        Some(content_type) => TEXT_TYPES.iter().any(|text| contains(content_type, text)),
        None => false,
    }
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack
        .windows(needle.len())
        .any(|window| window == needle)
}

/// A list of header or form pairs, in the order Ruby gives them, each name once
/// (the first wins: `hash2StringMap` used `emplace`). Strings are cut at NUL.
#[derive(Default)]
pub struct Pairs {
    items: Vec<(CString, CString)>,
}

impl Pairs {
    fn insert(&mut self, key: &[u8], value: &[u8]) {
        let key = until_nul(key);
        if self.items.iter().any(|(k, _)| k.as_bytes() == key) {
            return;
        }
        self.items.push((cstring(key), cstring(until_nul(value))));
    }

    fn as_host(&self) -> Vec<HttpPair> {
        self.items
            .iter()
            .map(|(key, value)| HttpPair {
                key: key.as_ptr(),
                value: value.as_ptr(),
            })
            .collect()
    }
}

/// A `CString` from bytes with no NUL in them (callers cut at the first one).
fn cstring(bytes: &[u8]) -> CString {
    // SAFETY: the callers pass `until_nul` output, which has no NUL byte.
    unsafe { CString::from_vec_unchecked(bytes.to_vec()) }
}

/// `SafeStringValue`: the argument's bytes, through `to_str` as Ruby does.
fn string_bytes(ruby: &Ruby, value: Value) -> Result<Vec<u8>, Error> {
    let mut raw = value.as_raw();
    let converted = binding::protect_raw(|| unsafe { rb_sys::rb_string_value(&mut raw) })?;
    let string = RString::from_value(converted).ok_or_else(|| {
        Error::new(
            ruby.exception_type_error(),
            "no implicit conversion into String",
        )
    })?;
    Ok(unsafe { string.as_slice() }.to_vec())
}

/// `hash2StringMap`: a Hash of strings as pairs. `Check_Type(hash, T_HASH)` is
/// Ruby's own TypeError; a key or value that is not a string is refused by
/// `SafeStringValue`.
fn hash_pairs(ruby: &Ruby, value: Value) -> Result<Pairs, Error> {
    binding::protect_raw(|| unsafe {
        rb_sys::rb_check_type(
            value.as_raw(),
            rb_sys::ruby_value_type::RUBY_T_HASH as c_int,
        );
        rb_sys::Qnil as VALUE
    })?;
    let hash = RHash::from_value(value).ok_or_else(|| {
        Error::new(
            ruby.exception_type_error(),
            "wrong argument type (expected Hash)",
        )
    })?;
    let keys: RArray = value.funcall("keys", ())?;
    let mut pairs = Pairs::default();
    for index in 0..keys.len() {
        let key: Value = keys.entry(index as isize)?;
        let key_bytes = string_bytes(ruby, key)?;
        let key_string = ruby.str_from_slice(&key_bytes);
        let entry: Value = hash.aref(key_string)?;
        let value_bytes = string_bytes(ruby, entry)?;
        pairs.insert(&key_bytes, &value_bytes);
    }
    Ok(pairs)
}

/// A request as the C++ built it: the method, the URL, the flags and the strings.
struct Request {
    method: &'static str,
    url: CString,
    follow: bool,
    headers: Pairs,
    form: Option<Pairs>,
    body: Option<CString>,
    content_type: Option<CString>,
}

/// The response, copied out of the host's and released.
struct Reply {
    status: i32,
    body: Vec<u8>,
    headers: Vec<(Vec<u8>, Vec<u8>)>,
}

/// `perform`: the host's request, with the GVL released; the failure text
/// becomes `MKXPError`.
fn perform(ruby: &Ruby, request: &Request) -> Result<Reply, Error> {
    let table = host::engine(ruby)?;
    let http: *const HostHttp = unsafe { (table.http)() };
    let destination = request.url.to_string_lossy().into_owned();
    if http.is_null() {
        return Err(host::mkxp_error(
            ruby,
            format!("Failed to {} {} (no HTTP)", request.method, destination),
        ));
    }
    let http = unsafe { &*http };

    let headers = request.headers.as_host();
    let form = request
        .form
        .as_ref()
        .map(Pairs::as_host)
        .unwrap_or_default();
    let (body_ptr, body_len) = match &request.body {
        Some(body) => (body.as_ptr() as *const u8, body.as_bytes().len()),
        None => (std::ptr::null(), 0),
    };
    let content_type = request
        .content_type
        .as_ref()
        .map_or(std::ptr::null(), |text| text.as_ptr());
    let method = cstring(request.method.as_bytes());
    let follow = request.follow as c_int;

    let mut out = HttpResponse {
        error: std::ptr::null(),
        status: 0,
        body: std::ptr::null(),
        body_length: 0,
        headers: std::ptr::null(),
        header_count: 0,
        owner: std::ptr::null_mut(),
    };
    let completed = host::without_gvl(|| unsafe {
        (http.request)(
            method.as_ptr(),
            request.url.as_ptr(),
            follow,
            headers.as_ptr(),
            headers.len(),
            form.as_ptr(),
            form.len(),
            body_ptr,
            body_len,
            content_type,
            &mut out,
        );
    });
    if completed.is_none() {
        unsafe { (http.release)(&mut out) };
        return Err(host::mkxp_error(
            ruby,
            format!("Failed to {} {} (host error)", request.method, destination),
        ));
    }

    // SAFETY: the host keeps these strings and pairs until release.
    if let Some(message) = unsafe { host::c_text(out.error) } {
        unsafe { (http.release)(&mut out) };
        return Err(host::mkxp_error(
            ruby,
            String::from_utf8_lossy(&message).into_owned(),
        ));
    }
    let body = if out.body.is_null() || out.body_length == 0 {
        Vec::new()
    } else {
        unsafe { std::slice::from_raw_parts(out.body, out.body_length) }.to_vec()
    };
    let mut headers: Vec<(Vec<u8>, Vec<u8>)> = Vec::new();
    for index in 0..out.header_count {
        let pair = unsafe { &*out.headers.add(index) };
        let key = unsafe { host::c_text(pair.key) }.unwrap_or_default();
        let value = unsafe { host::c_text(pair.value) }.unwrap_or_default();
        // `_headers[key] = value`: the last value wins, the first position stays.
        match headers.iter_mut().find(|(k, _)| *k == key) {
            Some(entry) => entry.1 = value,
            None => headers.push((key, value)),
        }
    }
    let reply = Reply {
        status: out.status,
        body,
        headers,
    };
    unsafe { (http.release)(&mut out) };
    Ok(reply)
}

/// `formResponse`: `{status:, body:, headers:}`.
fn form_response(ruby: &Ruby, reply: Reply) -> Result<Value, Error> {
    let content_type = reply
        .headers
        .iter()
        .find(|(key, _)| key.as_slice() == b"Content-Type")
        .map(|(_, value)| value.as_slice());
    let body = if body_is_text(content_type) {
        ruby.enc_str_new(&reply.body[..], ruby.utf8_encindex())
            .as_value()
    } else {
        ruby.str_from_slice(&reply.body).as_value()
    };
    let headers = ruby.hash_new();
    for (key, value) in &reply.headers {
        headers.aset(
            ruby.enc_str_new(until_nul(key), ruby.utf8_encindex()),
            ruby.enc_str_new(until_nul(value), ruby.utf8_encindex()),
        )?;
    }
    let hash = ruby.hash_new();
    hash.aset(
        ruby.to_symbol("status"),
        ruby.integer_from_i64(reply.status as i64),
    )?;
    hash.aset(ruby.to_symbol("body"), body)?;
    hash.aset(ruby.to_symbol("headers"), headers)?;
    Ok(hash.as_value())
}

/// `HTTPLite.get(path, headers = nil, redirect = nil)`.
fn http_get(ruby: &Ruby, argv: &[Value]) -> Result<Value, Error> {
    binding::arity_range(argv.len(), 1, 3).map_err(|error| binding::arg_error(ruby, error))?;
    let path = string_bytes(ruby, argv[0])?;
    let follow = match argv.get(2) {
        Some(value) => binding::bool_value(ruby, *value)?,
        None => false,
    };
    let headers = optional_headers(ruby, argv.get(1).copied())?;
    let request = Request {
        method: "GET",
        url: cstring(until_nul(&path)),
        follow,
        headers,
        form: None,
        body: None,
        content_type: None,
    };
    let reply = perform(ruby, &request)?;
    form_response(ruby, reply)
}

/// `HTTPLite.post(path, post_data, headers = nil, redirect = nil)`.
fn http_post(ruby: &Ruby, argv: &[Value]) -> Result<Value, Error> {
    binding::arity_range(argv.len(), 2, 4).map_err(|error| binding::arg_error(ruby, error))?;
    let path = string_bytes(ruby, argv[0])?;
    let follow = match argv.get(3) {
        Some(value) => binding::bool_value(ruby, *value)?,
        None => false,
    };
    let headers = optional_headers(ruby, argv.get(2).copied())?;
    let form = hash_pairs(ruby, argv[1])?;
    let request = Request {
        method: "POST",
        url: cstring(until_nul(&path)),
        follow,
        headers,
        form: Some(form),
        body: None,
        content_type: None,
    };
    let reply = perform(ruby, &request)?;
    form_response(ruby, reply)
}

/// `HTTPLite.post_body(path, body, content_type, headers = nil)`. The body is
/// sent as bytes up to its first NUL, as `post(const char *, ...)` did; redirects
/// are always followed.
fn http_post_body(ruby: &Ruby, argv: &[Value]) -> Result<Value, Error> {
    binding::arity_range(argv.len(), 3, 4).map_err(|error| binding::arg_error(ruby, error))?;
    let path = string_bytes(ruby, argv[0])?;
    let body = string_bytes(ruby, argv[1])?;
    let content_type = string_bytes(ruby, argv[2])?;
    let headers = optional_headers(ruby, argv.get(3).copied())?;
    let request = Request {
        method: "POST",
        url: cstring(until_nul(&path)),
        follow: true,
        headers,
        form: None,
        body: Some(cstring(until_nul(&body))),
        content_type: Some(cstring(until_nul(&content_type))),
    };
    let reply = perform(ruby, &request)?;
    form_response(ruby, reply)
}

/// The optional headers argument: `nil` (or none) is no headers.
fn optional_headers(ruby: &Ruby, value: Option<Value>) -> Result<Pairs, Error> {
    match value {
        Some(value) if !value.is_nil() => hash_pairs(ruby, value),
        _ => Ok(Pairs::default()),
    }
}

// --- JSON ----------------------------------------------------------------------

/// The host's JSON table, or a MKXPError when the host installed none (the
/// engine always does; this is not a Ruby-visible case in practice).
fn json_table(ruby: &Ruby) -> Result<&'static HostJson, Error> {
    let table = unsafe { (host::engine(ruby)?.json)() };
    if table.is_null() {
        return Err(host::mkxp_error(
            ruby,
            "HTTPLite::JSON: the host has no JSON",
        ));
    }
    Ok(unsafe { &*table })
}

/// An owned JSON value: released on drop unless it was handed over (`into_raw`)
/// to a container, which keeps it.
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
/// had it (its `is_number` is true for integers too).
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
            Ok(ruby
                .enc_str_new(until_nul(bytes), ruby.utf8_encindex())
                .as_value())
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
                let mut key: *const std::ffi::c_char = std::ptr::null();
                let member = unsafe { (table.member_at)(user, value, index, &mut key) };
                let key_bytes = unsafe { host::c_text(key) }.unwrap_or_default();
                let converted = json_to_ruby(ruby, table, member)?;
                hash.aset(
                    ruby.enc_str_new(until_nul(&key_bytes), ruby.utf8_encindex()),
                    converted,
                )?;
            }
            Ok(hash.as_value())
        }
        _ => Ok(ruby.qnil().as_value()),
    }
}

/// `rb2json`: a Ruby value as a host JSON value. Anything but nil, Float,
/// String, true, false, Integer (Fixnum), Array and Hash is refused with the
/// C++'s message.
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
            (table.string)(user, cut.as_ptr() as *const _, cut.len())
        }));
    }
    match binding::value_kind(value) {
        Kind::True => return Ok(wrap(unsafe { (table.boolean)(user, 1) })),
        Kind::False => return Ok(wrap(unsafe { (table.boolean)(user, 0) })),
        Kind::Fixnum => {
            // json::value(NUM2DBL(v)): a number, as a double.
            let number = i64::try_convert(value)?;
            return Ok(wrap(unsafe { (table.number)(user, number as f64) }));
        }
        _ => {}
    }
    if let Some(array) = RArray::from_value(value) {
        let out = wrap(unsafe { (table.array)(user) });
        for index in 0..array.len() {
            let element: Value = array.entry(index as isize)?;
            let converted = ruby_to_json(ruby, table, element)?;
            unsafe { (table.push)(user, out.value, converted.into_raw()) };
        }
        return Ok(out);
    }
    if value.is_kind_of(ruby.class_hash()) {
        let out = wrap(unsafe { (table.object)(user) });
        let hash = RHash::from_value(value)
            .ok_or_else(|| host::mkxp_error(ruby, "Invalid value for JSON"))?;
        let keys: RArray = value.funcall("keys", ())?;
        for index in 0..keys.len() {
            let key: Value = keys.entry(index as isize)?;
            let key_bytes = string_bytes(ruby, key)?;
            let key_string = ruby.str_from_slice(&key_bytes);
            let member: Value = hash.aref(key_string)?;
            let converted = ruby_to_json(ruby, table, member)?;
            let cut = until_nul(&key_bytes);
            let key_c = cstring(cut);
            // `if (!ret.contains(key)) ret.set(key, converted)`: the first key wins.
            let present = unsafe { (table.member)(user, out.value, key_c.as_ptr(), 0) } != 0;
            if !present {
                unsafe {
                    (table.set_member)(user, out.value, key_c.as_ptr(), converted.into_raw())
                };
            }
        }
        return Ok(out);
    }
    let inspected = value.inspect();
    let shown = until_nul(inspected.as_bytes());
    Err(host::mkxp_error(
        ruby,
        format!("Invalid value for JSON: {}", String::from_utf8_lossy(shown)),
    ))
}

/// `HTTPLite::JSON.parse(text)`: the host's JSON5 parser; a failure raises
/// `Failed to parse JSON: <reason>`.
fn json_parse(ruby: &Ruby, argv: &[Value]) -> Result<Value, Error> {
    binding::arity(argv.len(), 1).map_err(|error| binding::arg_error(ruby, error))?;
    let text = string_bytes(ruby, argv[0])?;
    let cut = until_nul(&text);
    let table = json_table(ruby)?;
    let mut error: *mut std::ffi::c_char = std::ptr::null_mut();
    let handle =
        unsafe { (table.parse)(table.user, cut.as_ptr() as *const _, cut.len(), &mut error) };
    if handle == 0 {
        let reason = unsafe { host::c_text(error) }.unwrap_or_else(|| b"JSON parse error".to_vec());
        if !error.is_null() {
            unsafe { (table.free_string)(table.user, error) };
        }
        return Err(host::mkxp_error(
            ruby,
            format!("Failed to parse JSON: {}", String::from_utf8_lossy(&reason)),
        ));
    }
    let owned = Owned {
        table,
        value: handle,
    };
    json_to_ruby(ruby, table, owned.value)
}

/// `HTTPLite::JSON.stringify(obj)`: the value as JSON5, two spaces per level.
fn json_stringify(ruby: &Ruby, argv: &[Value]) -> Result<Value, Error> {
    binding::arity(argv.len(), 1).map_err(|error| binding::arg_error(ruby, error))?;
    let table = json_table(ruby)?;
    let owned = ruby_to_json(ruby, table, argv[0])?;
    let text = unsafe { (table.stringify)(table.user, owned.value, 2) };
    let bytes = if text.is_null() {
        Vec::new()
    } else {
        let copied = unsafe { host::c_text(text) }.unwrap_or_default();
        unsafe { (table.free_string)(table.user, text) };
        copied
    };
    Ok(ruby
        .enc_str_new(until_nul(&bytes), ruby.utf8_encindex())
        .as_value())
}

/// Defines `HTTPLite` (`get`, `post`, `post_body`) and `HTTPLite::JSON`.
pub fn define(ruby: &Ruby) -> Result<(), Error> {
    let net: RModule = ruby.define_module("HTTPLite")?;
    net.define_module_function("get", function!(http_get, -1))?;
    net.define_module_function("post", function!(http_post, -1))?;
    net.define_module_function("post_body", function!(http_post_body, -1))?;
    let json = net.define_module("JSON")?;
    json.define_module_function("stringify", function!(json_stringify, -1))?;
    json.define_module_function("parse", function!(json_parse, -1))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_bodies_are_the_listed_types() {
        assert!(body_is_text(Some(b"text/html; charset=utf-8")));
        assert!(body_is_text(Some(b"application/json")));
        assert!(body_is_text(Some(b"image/svg+xml")));
        assert!(!body_is_text(Some(b"image/png")));
        assert!(!body_is_text(None));
        // A case-sensitive substring test, as the C++ did.
        assert!(!body_is_text(Some(b"TEXT/HTML")));
    }

    #[test]
    fn pairs_keep_the_first_name_and_cut_at_nul() {
        let mut pairs = Pairs::default();
        pairs.insert(b"A", b"1");
        pairs.insert(b"A", b"2");
        pairs.insert(b"B\0x", b"3\0y");
        assert_eq!(pairs.items.len(), 2);
        assert_eq!(pairs.items[0].1.as_bytes(), b"1");
        assert_eq!(pairs.items[1].0.as_bytes(), b"B");
        assert_eq!(pairs.items[1].1.as_bytes(), b"3");
    }
}
