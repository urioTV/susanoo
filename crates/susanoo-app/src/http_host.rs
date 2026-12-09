//! `MkxpzHostHttp` (the old host ABI): HTTP for the HTTPLite module, with
//! ureq (TLS through rustls and the Mozilla roots in webpki-roots). The
//! engine's `net/net.cpp` only converts between its maps and these pairs.

use std::ffi::{CStr, CString, c_char};
#[cfg(not(target_os = "wasi"))]
use std::io::Read;
use std::panic::{self, AssertUnwindSafe};

/// `MkxpzHttpPair`.
#[repr(C)]
pub struct Pair {
    key: *const c_char,
    value: *const c_char,
}

/// `MkxpzHttpResponse`.
#[repr(C)]
pub struct Response {
    error: *const c_char,
    status: i32,
    body: *const u8,
    body_length: usize,
    headers: *const Pair,
    header_count: usize,
    owner: *mut Owned,
}

/// What a response's pointers point into, until `release`.
pub struct Owned {
    error: Option<CString>,
    body: Vec<u8>,
    strings: Vec<CString>,
    pairs: Vec<Pair>,
}

/// `MkxpzHostHttp`.
#[repr(C)]
pub struct HostHttp {
    request: unsafe extern "C" fn(
        *const c_char,
        *const c_char,
        i32,
        *const Pair,
        usize,
        *const Pair,
        usize,
        *const u8,
        usize,
        *const c_char,
        *mut Response,
    ),
    release: unsafe extern "C" fn(*mut Response),
}

/// The table handed to the engine.
pub const HOST_HTTP: HostHttp = HostHttp { request, release };

/// What the engine asked for.
pub struct Request {
    pub method: String,
    pub url: String,
    pub follow_redirects: bool,
    pub headers: Vec<(String, String)>,
    pub form: Vec<(String, String)>,
    pub body: Vec<u8>,
    pub content_type: Option<String>,
}

/// What came back: status, `Title-Case` headers (as the binding looks up
/// `Content-Type`), body.
#[derive(Debug)]
pub struct Reply {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

/// The message the engine throws for a failed request. The host words it,
/// since it holds the method and the URL: `Failed to GET <url> (<reason>)`.
pub fn failure(request: &Request, reason: &str) -> String {
    format!("Failed to {} {} ({})", request.method, request.url, reason)
}

/// `content-type` → `Content-Type`.
pub fn title_case(name: &str) -> String {
    name.split('-')
        .map(|part| {
            let mut chars = part.chars();
            match chars.next() {
                Some(first) => first.to_ascii_uppercase().to_string() + chars.as_str(),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join("-")
}

/// A WASI guest has no network: every request fails as an offline device's
/// would, and the game takes its no-internet path.
#[cfg(target_os = "wasi")]
pub fn perform(_request: &Request) -> Result<Reply, String> {
    Err("network unavailable".to_string())
}

/// Performs `request`. Any status is a reply; only transport errors fail.
#[cfg(not(target_os = "wasi"))]
pub fn perform(request: &Request) -> Result<Reply, String> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .max_redirects(if request.follow_redirects { 10 } else { 0 })
        .build()
        .into();
    let response = if request.method.eq_ignore_ascii_case("POST") {
        let mut builder = agent.post(&request.url);
        for (k, v) in &request.headers {
            builder = builder.header(k, v);
        }
        if !request.form.is_empty() {
            builder.send_form(request.form.iter().map(|(k, v)| (k.as_str(), v.as_str())))
        } else {
            if let Some(content_type) = &request.content_type {
                builder = builder.header("Content-Type", content_type);
            }
            builder.send(&request.body[..])
        }
    } else {
        let mut builder = agent.get(&request.url);
        for (k, v) in &request.headers {
            builder = builder.header(k, v);
        }
        builder.call()
    }
    .map_err(|error| error.to_string())?;

    let status = response.status().as_u16();
    let headers = response
        .headers()
        .iter()
        .map(|(k, v)| {
            (
                title_case(k.as_str()),
                String::from_utf8_lossy(v.as_bytes()).into(),
            )
        })
        .collect();
    let mut body = Vec::new();
    response
        .into_body()
        .into_reader()
        .read_to_end(&mut body)
        .map_err(|error| error.to_string())?;
    Ok(Reply {
        status,
        headers,
        body,
    })
}

/// # Safety
/// NULL or a C string.
unsafe fn text(p: *const c_char) -> String {
    if p.is_null() {
        String::new()
    } else {
        // SAFETY: as documented.
        unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned()
    }
}

/// # Safety
/// `pairs` holds `count` pairs of C strings (or is NULL with 0).
unsafe fn pairs(pairs: *const Pair, count: usize) -> Vec<(String, String)> {
    if pairs.is_null() || count == 0 {
        return Vec::new();
    }
    // SAFETY: as documented.
    unsafe { std::slice::from_raw_parts(pairs, count) }
        .iter()
        // SAFETY: as documented.
        .map(|p| unsafe { (text(p.key), text(p.value)) })
        .collect()
}

fn c_string(s: &str) -> CString {
    CString::new(s.replace('\0', "")).unwrap_or_default()
}

#[allow(clippy::too_many_arguments)]
unsafe extern "C" fn request(
    method: *const c_char,
    url: *const c_char,
    follow: i32,
    headers: *const Pair,
    header_count: usize,
    form: *const Pair,
    form_count: usize,
    body: *const u8,
    body_length: usize,
    content_type: *const c_char,
    out: *mut Response,
) {
    // SAFETY: the caller passes what susanoo-host.h documents.
    let request = unsafe {
        Request {
            method: text(method),
            url: text(url),
            follow_redirects: follow != 0,
            headers: pairs(headers, header_count),
            form: pairs(form, form_count),
            body: if body.is_null() {
                Vec::new()
            } else {
                std::slice::from_raw_parts(body, body_length).to_vec()
            },
            content_type: (!content_type.is_null()).then(|| text(content_type)),
        }
    };
    let result = panic::catch_unwind(AssertUnwindSafe(|| perform(&request)))
        .unwrap_or_else(|_| Err("panicked".into()));
    let mut owned = Box::new(Owned {
        error: None,
        body: Vec::new(),
        strings: Vec::new(),
        pairs: Vec::new(),
    });
    let mut status = 0;
    match result {
        Ok(reply) => {
            status = i32::from(reply.status);
            owned.body = reply.body;
            for (k, v) in &reply.headers {
                owned.strings.push(c_string(k));
                owned.strings.push(c_string(v));
            }
            owned.pairs = owned
                .strings
                .chunks(2)
                .map(|kv| Pair {
                    key: kv[0].as_ptr(),
                    value: kv[1].as_ptr(),
                })
                .collect();
        }
        Err(reason) => owned.error = Some(c_string(&failure(&request, &reason))),
    }
    let response = Response {
        error: owned
            .error
            .as_ref()
            .map_or(std::ptr::null(), |e| e.as_ptr()),
        status,
        body: owned.body.as_ptr(),
        body_length: owned.body.len(),
        headers: owned.pairs.as_ptr(),
        header_count: owned.pairs.len(),
        owner: Box::into_raw(owned),
    };
    // SAFETY: the caller passes a writable response.
    unsafe { out.write(response) };
}

/// # Safety
/// `response` was filled by `request` and is not used again.
unsafe extern "C" fn release(response: *mut Response) {
    // SAFETY: as documented.
    let response = unsafe { &mut *response };
    if !response.owner.is_null() {
        // SAFETY: the owner came from Box::into_raw in `request`.
        drop(unsafe { Box::from_raw(response.owner) });
        response.owner = std::ptr::null_mut();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_names_are_title_case() {
        assert_eq!(title_case("content-type"), "Content-Type");
        assert_eq!(title_case("x-request-id"), "X-Request-Id");
        assert_eq!(title_case("etag"), "Etag");
    }

    #[test]
    fn a_bad_url_fails_without_panicking() {
        let request = Request {
            method: "GET".into(),
            url: "not a url".into(),
            follow_redirects: true,
            headers: Vec::new(),
            form: Vec::new(),
            body: Vec::new(),
            content_type: None,
        };
        assert!(perform(&request).is_err());
    }

    #[test]
    fn a_failure_names_the_request_as_the_engine_does() {
        let request = Request {
            method: "POST".into(),
            url: "http://example.test/x".into(),
            follow_redirects: false,
            headers: Vec::new(),
            form: Vec::new(),
            body: Vec::new(),
            content_type: None,
        };
        assert_eq!(
            failure(&request, "boom"),
            "Failed to POST http://example.test/x (boom)"
        );
    }

    #[test]
    fn the_host_hands_back_the_failure_message() {
        let method = CString::new("GET").unwrap();
        let url = CString::new("not a url").unwrap();
        let mut out = std::mem::MaybeUninit::<Response>::uninit();
        // SAFETY: the pointers are valid C strings or NULL with 0 counts, and
        // `out` is writable; the response is read and released once.
        unsafe {
            request(
                method.as_ptr(),
                url.as_ptr(),
                1,
                std::ptr::null(),
                0,
                std::ptr::null(),
                0,
                std::ptr::null(),
                0,
                std::ptr::null(),
                out.as_mut_ptr(),
            );
            let mut response = out.assume_init();
            assert!(!response.error.is_null());
            let message = CStr::from_ptr(response.error)
                .to_string_lossy()
                .into_owned();
            assert!(
                message.starts_with("Failed to GET not a url ("),
                "{message}"
            );
            assert_eq!(response.status, 0);
            assert!(response.body.is_null() || response.body_length == 0);
            release(&mut response);
            assert!(response.owner.is_null());
        }
    }
}
