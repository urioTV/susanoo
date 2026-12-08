//! Text for the engine, drawn by `susanoo-font`.
//!
//! When the engine is built with `host_text` it draws through these functions
//! (see `MkxpzHostFont` in the old host ABI). A handle is a
//! boxed `susanoo_font::Font`, owned by the engine until it closes it. Every
//! entry point is caught: a panic gives the engine a failure, never an unwind
//! across the C boundary (as in `input.rs`).

use std::borrow::Cow;
use std::ffi::{c_char, c_int, c_void};
use std::panic::{self, AssertUnwindSafe};
use std::ptr;

use susanoo_font::{Font, Mode, NameEntry, Style, family_style, sfnt_names, windows_ppem};

/// `MkxpzHostFont` from the old host ABI.
#[repr(C)]
pub struct HostFont {
    open: unsafe extern "C" fn(*mut c_void, *const u8, usize, c_int, c_int) -> *mut c_void,
    close: unsafe extern "C" fn(*mut c_void, *mut c_void),
    configure: unsafe extern "C" fn(*mut c_void, *mut c_void, c_int, c_int),
    metrics: unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_int, *mut c_int, *mut c_int),
    size: unsafe extern "C" fn(
        *mut c_void,
        *mut c_void,
        *const c_char,
        usize,
        *mut c_int,
        *mut c_int,
    ) -> c_int,
    fit: unsafe extern "C" fn(
        *mut c_void,
        *mut c_void,
        *const c_char,
        usize,
        c_int,
        *mut usize,
    ) -> c_int,
    advance: unsafe extern "C" fn(*mut c_void, *mut c_void, u32) -> c_int,
    render: unsafe extern "C" fn(
        *mut c_void,
        *mut c_void,
        *const c_char,
        usize,
        *const u8,
        c_int,
        *mut u8,
        c_int,
        c_int,
        c_int,
    ) -> c_int,
    user: *mut c_void,
    windows_ppem: unsafe extern "C" fn(*mut c_void, *const u8, usize, c_int) -> c_int,
    sfnt_names_open: unsafe extern "C" fn(*mut c_void, *const u8, usize, *mut usize) -> *mut c_void,
    sfnt_names_entry: unsafe extern "C" fn(
        *mut c_void,
        *mut c_void,
        usize,
        *mut u32,
        *mut *const u8,
        *mut usize,
        *mut *const u8,
        *mut usize,
    ) -> c_int,
    sfnt_names_close: unsafe extern "C" fn(*mut c_void, *mut c_void),
    family_style: unsafe extern "C" fn(
        *mut c_void,
        *const u8,
        usize,
        *mut c_char,
        usize,
        *mut c_char,
        usize,
    ) -> c_int,
}

/// The table handed to the engine.
pub const HOST_FONT: HostFont = HostFont {
    open,
    close,
    configure,
    metrics,
    size,
    fit,
    advance,
    render,
    user: ptr::null_mut(),
    windows_ppem: windows_ppem_entry,
    sfnt_names_open,
    sfnt_names_entry,
    sfnt_names_close,
    family_style: family_style_entry,
};

/// Opens a face the engine asked for, as `open` does, for callers inside this
/// crate (`font_host`): a boxed `susanoo_font::Font`, or null.
pub(crate) fn open_handle(bytes: &[u8], ppem: i32, kerning: bool) -> *mut c_void {
    match Font::new(bytes.to_vec(), ppem, kerning) {
        Ok(font) => Box::into_raw(Box::new(font)).cast(),
        Err(_) => ptr::null_mut(),
    }
}

/// Runs `body` on the font behind `handle`. `None` when the handle is null or
/// the body panics.
fn with_font<R>(handle: *mut c_void, body: impl FnOnce(&mut Font) -> R) -> Option<R> {
    panic::catch_unwind(AssertUnwindSafe(|| {
        if handle.is_null() {
            return None;
        }
        // SAFETY: the caller passes null or a live handle from `open`, which
        // is a boxed `Font` (see the module docs).
        let font = unsafe { &mut *handle.cast::<Font>() };
        Some(body(font))
    }))
    .ok()
    .flatten()
}

/// The text the engine passed, as UTF-8 (invalid bytes are replaced).
///
/// # Safety
/// `text` must point to `length` readable bytes, or be null when `length` is 0.
unsafe fn utf8_text<'a>(text: *const c_char, length: usize) -> Cow<'a, str> {
    if text.is_null() || length == 0 {
        return Cow::Borrowed("");
    }
    // SAFETY: the caller passes `length` readable bytes (see above).
    let bytes = unsafe { std::slice::from_raw_parts(text.cast::<u8>(), length) };
    String::from_utf8_lossy(bytes)
}

/// Writes an out-parameter if the engine gave one.
///
/// # Safety
/// `out`, when not null, must be writable for one `c_int`.
unsafe fn write_int(out: *mut c_int, value: i32) {
    if !out.is_null() {
        // SAFETY: the caller passes a writable int (see above).
        unsafe { *out = value };
    }
}

/// # Safety
/// `data` must point to `size` readable bytes, or be null.
unsafe extern "C" fn open(
    _user: *mut c_void,
    data: *const u8,
    size: usize,
    ppem: c_int,
    kerning: c_int,
) -> *mut c_void {
    panic::catch_unwind(AssertUnwindSafe(|| {
        if data.is_null() || size == 0 {
            return ptr::null_mut();
        }
        // SAFETY: the caller passes `size` readable bytes; they are copied.
        let bytes = unsafe { std::slice::from_raw_parts(data, size) }.to_vec();
        match Font::new(bytes, ppem, kerning != 0) {
            Ok(font) => Box::into_raw(Box::new(font)).cast(),
            Err(_) => ptr::null_mut(),
        }
    }))
    .unwrap_or(ptr::null_mut())
}

/// # Safety
/// `handle` must be null or a handle from `open` that is closed only once.
unsafe extern "C" fn close(_user: *mut c_void, handle: *mut c_void) {
    if handle.is_null() {
        return;
    }
    let _ = panic::catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: the engine closes each handle once (see above).
        drop(unsafe { Box::from_raw(handle.cast::<Font>()) });
    }));
}

/// # Safety
/// `handle` must be null or a live handle from `open`.
unsafe extern "C" fn configure(
    _user: *mut c_void,
    handle: *mut c_void,
    style: c_int,
    outline: c_int,
) {
    let _ = with_font(handle, |font| {
        font.configure(Style::from_flags(style as u32), outline);
    });
}

/// # Safety
/// `handle` must be null or a live handle from `open`; the outputs must be
/// writable or null.
unsafe extern "C" fn metrics(
    _user: *mut c_void,
    handle: *mut c_void,
    height: *mut c_int,
    ascent: *mut c_int,
    descent: *mut c_int,
) {
    let Some(metrics) = with_font(handle, |font| font.metrics()) else {
        return;
    };
    // SAFETY: the caller passes writable outputs or null (see above).
    unsafe {
        write_int(height, metrics.height);
        write_int(ascent, metrics.ascent);
        write_int(descent, metrics.descent);
    }
}

/// # Safety
/// `handle` must be null or a live handle from `open`; `text` must be valid
/// for `length` bytes; the outputs must be writable or null.
unsafe extern "C" fn size(
    _user: *mut c_void,
    handle: *mut c_void,
    text: *const c_char,
    length: usize,
    width: *mut c_int,
    height: *mut c_int,
) -> c_int {
    let Some(size) = with_font(handle, |font| {
        // SAFETY: the engine's contract for `text` (see above).
        let text = unsafe { utf8_text(text, length) };
        font.size(&text)
    }) else {
        return -1;
    };
    // SAFETY: the caller passes writable outputs or null (see above).
    unsafe {
        write_int(width, size.width);
        write_int(height, size.height);
    }
    0
}

/// # Safety
/// `handle` must be null or a live handle from `open`; `text` must be valid
/// for `length` bytes; `bytes` must be writable or null.
unsafe extern "C" fn fit(
    _user: *mut c_void,
    handle: *mut c_void,
    text: *const c_char,
    length: usize,
    max_width: c_int,
    bytes: *mut usize,
) -> c_int {
    let Some(fit) = with_font(handle, |font| {
        // SAFETY: the engine's contract for `text` (see above).
        let text = unsafe { utf8_text(text, length) };
        font.fit(&text, max_width)
    }) else {
        return 0;
    };
    if !bytes.is_null() {
        // SAFETY: the caller passes a writable size or null (see above).
        unsafe { *bytes = fit.bytes };
    }
    fit.chars as c_int
}

/// # Safety
/// `handle` must be null or a live handle from `open`.
unsafe extern "C" fn advance(_user: *mut c_void, handle: *mut c_void, codepoint: u32) -> c_int {
    with_font(handle, |font| {
        font.advance(char::from_u32(codepoint).unwrap_or('\u{FFFD}'))
    })
    .unwrap_or(-1)
}

/// # Safety
/// `handle` must be null or a live handle from `open`; `text` must be valid
/// for `length` bytes; `color` must hold four bytes; `pixels` must hold
/// `height` rows of `pitch` bytes, each row at least `width * 4` of them.
#[allow(clippy::too_many_arguments)]
unsafe extern "C" fn render(
    _user: *mut c_void,
    handle: *mut c_void,
    text: *const c_char,
    length: usize,
    color: *const u8,
    solid: c_int,
    pixels: *mut u8,
    width: c_int,
    height: c_int,
    pitch: c_int,
) -> c_int {
    if color.is_null() || pixels.is_null() || width < 0 || height < 0 || pitch < 0 {
        return -1;
    }
    if width == 0 || height == 0 {
        return 0;
    }
    let row = width as usize * 4;
    if (pitch as usize) < row {
        return -1;
    }
    // SAFETY: the caller passes four readable colour bytes (see above).
    let channels = unsafe { std::slice::from_raw_parts(color, 4) };
    let rgba = [channels[0], channels[1], channels[2], channels[3]];
    let mode = if solid != 0 {
        Mode::Solid
    } else {
        Mode::Blended
    };
    let Some(Ok(image)) = with_font(handle, |font| {
        // SAFETY: the engine's contract for `text` (see above).
        let text = unsafe { utf8_text(text, length) };
        font.render(&text, rgba, mode)
    }) else {
        return -1;
    };
    // The engine sized its surface with `size`; a mismatch means it did not.
    if image.width != width || image.height != height {
        return -1;
    }
    for y in 0..height as usize {
        let source = &image.rgba[y * row..(y + 1) * row];
        // SAFETY: the engine's buffer holds `height` rows of `pitch` bytes,
        // and `row` bytes fit in each (checked above).
        unsafe {
            ptr::copy_nonoverlapping(source.as_ptr(), pixels.add(y * pitch as usize), row);
        }
    }
    0
}

// The SFNT functions the engine's font-set scan and ppem choice need; both
// used FreeType in `font.cpp`. They are not in `HOST_FONT` yet. The engine
// table gains these fields, appended after `user`, with these C types (to be
// added to `MkxpzHostFont` in the old host ABI):
//
// ```c
// /* Font size the engine computes for `height` (VDMX, else the Windows
//  * calculation); 0 when not found or not scalable. */
// int (*windows_ppem)(void *user, const uint8_t *data, size_t size, int height);
//
// /* Name entries of an SFNT font. Returns a handle (NULL when the bytes are
//  * not SFNT) and the entry count in *count. */
// void *(*sfnt_names_open)(void *user, const uint8_t *data, size_t size, size_t *count);
//
// /* Entry index: key is platform << 16 | language; family and subfamily
//  * point at UTF-8 bytes (not NUL-terminated) valid until sfnt_names_close.
//  * Returns 0, or -1 when index is out of range. */
// int (*sfnt_names_entry)(void *user, void *names, size_t index, uint32_t *key,
//                         const uint8_t **family, size_t *family_len,
//                         const uint8_t **subfamily, size_t *subfamily_len);
//
// void (*sfnt_names_close)(void *user, void *names);
//
// /* FT_Face family_name and style_name of an SFNT font (face index 0), as
//  * ASCII, written NUL-terminated and truncated to cap - 1 bytes; a NULL
//  * buffer or a zero cap writes nothing. Returns 0, or -1 when the bytes are
//  * not a font FreeType would open. */
// int (*family_style)(void *user, const uint8_t *data, size_t size,
//                     char *family, size_t family_cap,
//                     char *style, size_t style_cap);
// ```
//
// Every entry point is caught, as the others are.

/// The `family_style` entry point (see the note above).
///
/// # Safety
/// `data` must point to `size` readable bytes, or be null. `family` and `style`,
/// when not null, must be writable for their capacities.
pub unsafe extern "C" fn family_style_entry(
    _user: *mut c_void,
    data: *const u8,
    size: usize,
    family: *mut c_char,
    family_cap: usize,
    style: *mut c_char,
    style_cap: usize,
) -> c_int {
    panic::catch_unwind(AssertUnwindSafe(|| {
        let Some(bytes) = (unsafe { bytes_or_empty(data, size) }) else {
            return -1;
        };
        let Some((family_name, style_name)) = family_style(bytes) else {
            return -1;
        };
        // SAFETY: the buffers are writable for their capacities (see above).
        unsafe {
            write_c_string(family, family_cap, &family_name);
            write_c_string(style, style_cap, &style_name);
        }
        0
    }))
    .unwrap_or(-1)
}

/// Writes `text` NUL-terminated into `out`, truncated to `cap - 1` bytes.
///
/// # Safety
/// `out` must be null or writable for `cap` bytes.
unsafe fn write_c_string(out: *mut c_char, cap: usize, text: &[u8]) {
    if out.is_null() || cap == 0 {
        return;
    }
    let n = text.len().min(cap - 1);
    // SAFETY: `out` is writable for `cap > n` bytes (see above).
    unsafe {
        std::ptr::copy_nonoverlapping(text.as_ptr(), out.cast::<u8>(), n);
        *out.add(n) = 0;
    }
}

/// The `windows_ppem` entry point (see the note above).
///
/// # Safety
/// `data` must point to `size` readable bytes, or be null.
pub unsafe extern "C" fn windows_ppem_entry(
    _user: *mut c_void,
    data: *const u8,
    size: usize,
    height: c_int,
) -> c_int {
    panic::catch_unwind(AssertUnwindSafe(|| {
        let Some(bytes) = (unsafe { bytes_or_empty(data, size) }) else {
            return 0;
        };
        windows_ppem(bytes, height)
    }))
    .unwrap_or(0)
}

/// # Safety
/// `data` must point to `size` readable bytes, or be null. `count`, when not
/// null, must be writable for one `size_t`.
pub unsafe extern "C" fn sfnt_names_open(
    _user: *mut c_void,
    data: *const u8,
    size: usize,
    count: *mut usize,
) -> *mut c_void {
    panic::catch_unwind(AssertUnwindSafe(|| {
        let Some(bytes) = (unsafe { bytes_or_empty(data, size) }) else {
            return ptr::null_mut();
        };
        let Some(names) = sfnt_names(bytes) else {
            return ptr::null_mut();
        };
        if !count.is_null() {
            // SAFETY: the caller passes a writable size_t (see above).
            unsafe { *count = names.len() };
        }
        Box::into_raw(Box::new(names)).cast()
    }))
    .unwrap_or(ptr::null_mut())
}

/// # Safety
/// `names` must be null or a handle from `sfnt_names_open`. The out-parameters,
/// when not null, must be writable for their types.
pub unsafe extern "C" fn sfnt_names_entry(
    _user: *mut c_void,
    names: *mut c_void,
    index: usize,
    key: *mut u32,
    family: *mut *const u8,
    family_len: *mut usize,
    subfamily: *mut *const u8,
    subfamily_len: *mut usize,
) -> c_int {
    panic::catch_unwind(AssertUnwindSafe(|| {
        if names.is_null() {
            return -1;
        }
        // SAFETY: a live handle from sfnt_names_open (see above).
        let entries = unsafe { &*names.cast::<Vec<NameEntry>>() };
        let Some(entry) = entries.get(index) else {
            return -1;
        };
        // SAFETY: writable out-parameters (see above); each is checked first.
        unsafe {
            if !key.is_null() {
                *key = entry.key;
            }
            if !family.is_null() {
                *family = entry.family.as_ptr();
            }
            if !family_len.is_null() {
                *family_len = entry.family.len();
            }
            if !subfamily.is_null() {
                *subfamily = entry.subfamily.as_ptr();
            }
            if !subfamily_len.is_null() {
                *subfamily_len = entry.subfamily.len();
            }
        }
        0
    }))
    .unwrap_or(-1)
}

/// # Safety
/// `names` must be null or a handle from `sfnt_names_open`, closed only once.
pub unsafe extern "C" fn sfnt_names_close(_user: *mut c_void, names: *mut c_void) {
    if names.is_null() {
        return;
    }
    let _ = panic::catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: the engine closes each handle once (see above).
        drop(unsafe { Box::from_raw(names.cast::<Vec<NameEntry>>()) });
    }));
}

/// The bytes the engine passed, or `None` for a null pointer (empty input is
/// an empty slice).
///
/// # Safety
/// `data` must point to `size` readable bytes, or be null.
unsafe fn bytes_or_empty<'a>(data: *const u8, size: usize) -> Option<&'a [u8]> {
    if data.is_null() {
        return (size == 0).then_some(&[][..]);
    }
    // SAFETY: the caller passes `size` readable bytes (see above).
    Some(unsafe { std::slice::from_raw_parts(data, size) })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::CString;

    fn bundled() -> Vec<u8> {
        std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../runtime/fonts/liberation.ttf"
        ))
        .expect("the bundled font is in the source tree")
    }

    /// Opens the bundled font through the table, as the engine does.
    fn open_bundled(ppem: c_int) -> *mut c_void {
        let data = bundled();
        // SAFETY: `data` is valid for its length for the duration of the call.
        unsafe { open(ptr::null_mut(), data.as_ptr(), data.len(), ppem, 1) }
    }

    #[test]
    fn open_refuses_bytes_that_are_not_a_font() {
        let junk = b"definitely not a font";
        // SAFETY: `junk` is valid for its length.
        let handle = unsafe { open(ptr::null_mut(), junk.as_ptr(), junk.len(), 16, 1) };
        assert!(handle.is_null());
    }

    #[test]
    fn open_refuses_null_and_empty_input() {
        // SAFETY: null with zero length is the documented refusal.
        assert!(unsafe { open(ptr::null_mut(), ptr::null(), 0, 16, 1) }.is_null());
    }

    #[test]
    fn size_and_metrics_through_the_table_match_the_crate() {
        let handle = open_bundled(24);
        assert!(!handle.is_null());
        let text = CString::new("Hello").unwrap();
        let (mut width, mut height) = (0, 0);
        // SAFETY: the handle is live and the text outlives the call.
        let status = unsafe {
            size(
                ptr::null_mut(),
                handle,
                text.as_ptr(),
                5,
                &mut width,
                &mut height,
            )
        };
        assert_eq!(status, 0);
        let direct = Font::new(bundled(), 24, true).unwrap().size("Hello");
        assert_eq!((width, height), (direct.width, direct.height));
        // SAFETY: closing the one handle opened above.
        unsafe { close(ptr::null_mut(), handle) };
    }

    #[test]
    fn render_fills_the_buffer_the_size_call_asked_for() {
        let handle = open_bundled(24);
        let text = CString::new("Hi").unwrap();
        let (mut width, mut height) = (0, 0);
        let color = [255u8, 255, 255, 255];
        // SAFETY: as above; the buffer is sized from `size`.
        unsafe {
            size(
                ptr::null_mut(),
                handle,
                text.as_ptr(),
                2,
                &mut width,
                &mut height,
            );
            let pitch = width * 4;
            let mut pixels = vec![0u8; (pitch * height) as usize];
            let status = render(
                ptr::null_mut(),
                handle,
                text.as_ptr(),
                2,
                color.as_ptr(),
                0,
                pixels.as_mut_ptr(),
                width,
                height,
                pitch,
            );
            assert_eq!(status, 0);
            assert!(pixels.as_chunks::<4>().0.iter().any(|px| px[3] > 0));
            // A size the engine did not ask for is refused, not written.
            let status = render(
                ptr::null_mut(),
                handle,
                text.as_ptr(),
                2,
                color.as_ptr(),
                0,
                pixels.as_mut_ptr(),
                width + 1,
                height,
                pitch,
            );
            assert_eq!(status, -1);
            close(ptr::null_mut(), handle);
        }
    }

    #[test]
    fn null_handles_are_harmless() {
        let (mut width, mut height) = (7, 7);
        // SAFETY: a null handle is what the functions must tolerate.
        unsafe {
            assert_eq!(
                size(
                    ptr::null_mut(),
                    ptr::null_mut(),
                    ptr::null(),
                    0,
                    &mut width,
                    &mut height
                ),
                -1
            );
            configure(ptr::null_mut(), ptr::null_mut(), 0, 0);
            close(ptr::null_mut(), ptr::null_mut());
        }
        assert_eq!((width, height), (7, 7));
    }

    #[test]
    fn advance_through_the_table_matches_the_crate() {
        let handle = open_bundled(24);
        // SAFETY: the handle is live until the close below.
        let through_table = unsafe { advance(ptr::null_mut(), handle, 'W' as u32) };
        assert_eq!(
            through_table,
            Font::new(bundled(), 24, true).unwrap().advance('W')
        );
        // SAFETY: the null handle is what advance must tolerate.
        assert_eq!(
            unsafe { advance(ptr::null_mut(), ptr::null_mut(), 'W' as u32) },
            -1
        );
        // SAFETY: closing the handle opened above.
        unsafe { close(ptr::null_mut(), handle) };
    }

    #[test]
    fn fit_reports_characters_and_bytes() {
        let handle = open_bundled(24);
        let text = CString::new("éé").unwrap();
        let mut bytes = 0usize;
        // SAFETY: the handle is live and the text outlives the call.
        let chars = unsafe {
            fit(
                ptr::null_mut(),
                handle,
                text.as_ptr(),
                4,
                100_000,
                &mut bytes,
            )
        };
        assert_eq!(chars, 2);
        assert_eq!(bytes, 4);
        // SAFETY: closing the handle opened above.
        unsafe { close(ptr::null_mut(), handle) };
    }

    #[test]
    fn sfnt_names_round_trip_through_the_handle() {
        let data = bundled();
        let mut count = 0usize;
        // SAFETY: `data` is valid for its length; `count` is writable.
        let names =
            unsafe { sfnt_names_open(ptr::null_mut(), data.as_ptr(), data.len(), &mut count) };
        assert!(!names.is_null());
        assert_eq!(count, 2, "two keys carry a family or subfamily");
        let mut family_len = 0usize;
        let mut family: *const u8 = ptr::null();
        let mut subfamily_len = 0usize;
        let mut subfamily: *const u8 = ptr::null();
        let mut key = 0u32;
        // SAFETY: the handle is live; every out-parameter is writable.
        let status = unsafe {
            sfnt_names_entry(
                ptr::null_mut(),
                names,
                0,
                &mut key,
                &mut family,
                &mut family_len,
                &mut subfamily,
                &mut subfamily_len,
            )
        };
        assert_eq!(status, 0);
        assert_eq!(key, 65536);
        // SAFETY: the family and subfamily point into the live handle.
        let (fam, sub) = unsafe {
            (
                std::slice::from_raw_parts(family, family_len),
                std::slice::from_raw_parts(subfamily, subfamily_len),
            )
        };
        assert_eq!(fam, b"Liberation Sans");
        assert_eq!(sub, b"Regular");
        // SAFETY: the handle is live.
        let out_of_range = unsafe {
            sfnt_names_entry(
                ptr::null_mut(),
                names,
                2,
                &mut key,
                &mut family,
                &mut family_len,
                &mut subfamily,
                &mut subfamily_len,
            )
        };
        assert_eq!(out_of_range, -1);
        // SAFETY: closing the handle opened above.
        unsafe { sfnt_names_close(ptr::null_mut(), names) };
    }

    #[test]
    fn sfnt_names_refuse_bytes_that_are_not_sfnt() {
        let junk = b"definitely not a font";
        let mut count = 7usize;
        // SAFETY: `junk` is valid for its length; `count` is writable.
        let names =
            unsafe { sfnt_names_open(ptr::null_mut(), junk.as_ptr(), junk.len(), &mut count) };
        assert!(names.is_null());
        assert_eq!(count, 7, "count is untouched on refusal");
        // SAFETY: null is the documented refusal.
        assert!(
            unsafe { sfnt_names_open(ptr::null_mut(), ptr::null(), 0, ptr::null_mut()) }.is_null()
        );
    }

    #[test]
    fn windows_ppem_entry_matches_the_crate() {
        let data = bundled();
        for height in [-40, -1, 0, 1, 16, 24, 96] {
            // SAFETY: `data` is valid for its length.
            let through =
                unsafe { windows_ppem_entry(ptr::null_mut(), data.as_ptr(), data.len(), height) };
            assert_eq!(through, windows_ppem(&data, height), "height {height}");
        }
        // SAFETY: null with zero length is the documented empty input.
        assert_eq!(
            unsafe { windows_ppem_entry(ptr::null_mut(), ptr::null(), 0, 16) },
            0
        );
    }

    #[test]
    fn family_style_writes_nul_terminated_truncated_strings() {
        let data = bundled();
        let mut family = [0x55u8; 64];
        let mut style = [0x55u8; 64];
        // SAFETY: `data` is valid for its length; the buffers are 64 bytes.
        let status = unsafe {
            family_style_entry(
                ptr::null_mut(),
                data.as_ptr(),
                data.len(),
                family.as_mut_ptr().cast(),
                family.len(),
                style.as_mut_ptr().cast(),
                style.len(),
            )
        };
        assert_eq!(status, 0);
        assert_eq!(&family[..16], b"Liberation Sans\0");
        assert_eq!(&style[..8], b"Regular\0");

        // Truncation: a cap of 5 leaves four bytes and the terminator.
        let mut short = [0x55u8; 5];
        // SAFETY: as above; `short` is 5 bytes.
        let status = unsafe {
            family_style_entry(
                ptr::null_mut(),
                data.as_ptr(),
                data.len(),
                short.as_mut_ptr().cast(),
                short.len(),
                ptr::null_mut(),
                0,
            )
        };
        assert_eq!(status, 0);
        assert_eq!(&short, b"Libe\0");
    }

    #[test]
    fn family_style_refuses_bytes_that_are_not_a_font() {
        let junk = b"definitely not a font";
        let mut family = [0x55u8; 8];
        // SAFETY: `junk` is valid for its length; `family` is 8 bytes.
        let status = unsafe {
            family_style_entry(
                ptr::null_mut(),
                junk.as_ptr(),
                junk.len(),
                family.as_mut_ptr().cast(),
                family.len(),
                ptr::null_mut(),
                0,
            )
        };
        assert_eq!(status, -1);
        assert_eq!(family, [0x55; 8], "untouched on refusal");
    }
}
