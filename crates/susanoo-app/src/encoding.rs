//! Text encodings for the engine, guessed and converted in Rust.
//!
//! When the engine is built with `host_encoding` it turns text of unknown
//! encoding into UTF-8 through these functions instead of uchardet and iconv
//! (see `MkxpzHostEncoding` in the old host ABI): a `Game.ini` title, which old
//! Japanese games write in Shift_JIS; `mkxp.json`; and font names stored as
//! UTF-16 or UTF-32. The guess is chardetng's, the detector Firefox uses for
//! unlabelled pages; encoding_rs converts.

use std::ffi::{CStr, c_char, c_int};
use std::panic::{self, AssertUnwindSafe};

use encoding_rs::{Encoding, UTF_16BE, UTF_16LE};

/// `MkxpzHostEncoding` from the old host ABI.
#[repr(C)]
pub struct HostEncoding {
    to_utf8:
        unsafe extern "C" fn(*const u8, usize, *const c_char, *mut *mut u8, *mut usize) -> c_int,
    release: unsafe extern "C" fn(*mut u8, usize),
}

/// The table handed to the engine.
pub const HOST_ENCODING: HostEncoding = HostEncoding {
    to_utf8: c_to_utf8,
    release,
};

/// Converts `bytes` in `charset` (a label such as `UTF-16BE` or `Shift_JIS`)
/// to UTF-8, or guesses the encoding when `charset` is `None`. `None` when the
/// label is unknown or the text is not valid in it.
pub fn to_utf8(bytes: &[u8], charset: Option<&str>) -> Option<String> {
    match charset {
        Some(label) => convert(bytes, label),
        None => Some(guess(bytes)),
    }
}

/// uchardet and iconv as mkxp-z used them: ASCII and valid UTF-8 are kept,
/// anything else is decoded in the encoding the detector settles on.
fn guess(bytes: &[u8]) -> String {
    if let Ok(text) = std::str::from_utf8(bytes) {
        return text.to_owned();
    }
    // A byte order mark decides, as it does for uchardet.
    if let Some((encoding, _)) = Encoding::for_bom(bytes) {
        return encoding.decode_with_bom_removal(bytes).0.into_owned();
    }
    let mut detector = chardetng::EncodingDetector::new();
    detector.feed(bytes, true);
    let encoding = detector.guess(None, true);
    // A short title gives the detector little to go on: "ゲーム" is six bytes
    // and reads as Cyrillic to it. RPG Maker's own encoding before Unicode was
    // Shift_JIS, so bytes that are valid Shift_JIS and spell kana are taken as
    // Japanese. Latin text with accents is rarely valid Shift_JIS (é is a
    // lead byte that needs a trail byte), and when it is, it spells no kana.
    if encoding != encoding_rs::SHIFT_JIS
        && let Some(text) = strict(encoding_rs::SHIFT_JIS, bytes)
        && text.chars().any(|c| ('\u{3041}'..='\u{30FA}').contains(&c))
    {
        return text;
    }
    encoding.decode_without_bom_handling(bytes).0.into_owned()
}

/// Strict conversion from a named encoding: malformed input is an error, as
/// it was with iconv.
fn convert(bytes: &[u8], label: &str) -> Option<String> {
    let upper = label.to_ascii_uppercase();
    match upper.as_str() {
        "UTF-8" | "ASCII" => return std::str::from_utf8(bytes).ok().map(str::to_owned),
        "UTF-32BE" | "UTF-32LE" => return utf32(bytes, upper == "UTF-32BE"),
        "UTF-16BE" => return strict(UTF_16BE, bytes),
        "UTF-16LE" => return strict(UTF_16LE, bytes),
        _ => {}
    }
    strict(Encoding::for_label(label.as_bytes())?, bytes)
}

fn strict(encoding: &'static Encoding, bytes: &[u8]) -> Option<String> {
    encoding
        .decode_without_bom_handling_and_without_replacement(bytes)
        .map(|text| text.into_owned())
}

/// UTF-32, which encoding_rs leaves out (it is not a web encoding).
fn utf32(bytes: &[u8], big_endian: bool) -> Option<String> {
    let (units, rest) = bytes.as_chunks::<4>();
    if !rest.is_empty() {
        return None;
    }
    units
        .iter()
        .map(|unit| {
            let value = if big_endian {
                u32::from_be_bytes(*unit)
            } else {
                u32::from_le_bytes(*unit)
            };
            char::from_u32(value)
        })
        .collect()
}

/// The engine's `toUtf8` entry point. `charset` is NULL to guess. On success
/// returns 0 and hands over `*size` bytes of UTF-8 (not NUL-terminated),
/// given back through `release`.
///
/// # Safety
/// `data` must point to `size` readable bytes (or be NULL with `size` 0);
/// `charset` must be NULL or NUL-terminated; the out-parameters writable.
unsafe extern "C" fn c_to_utf8(
    data: *const u8,
    size: usize,
    charset: *const c_char,
    out: *mut *mut u8,
    out_size: *mut usize,
) -> c_int {
    if out.is_null() || out_size.is_null() || (data.is_null() && size != 0) {
        return -1;
    }
    let bytes = if size == 0 {
        &[][..]
    } else {
        // SAFETY: as documented.
        unsafe { std::slice::from_raw_parts(data, size) }
    };
    let label = if charset.is_null() {
        None
    } else {
        // SAFETY: NUL-terminated (see above).
        match unsafe { CStr::from_ptr(charset) }.to_str() {
            Ok(label) => Some(label),
            Err(_) => return -1,
        }
    };
    let converted = panic::catch_unwind(AssertUnwindSafe(|| to_utf8(bytes, label)));
    let Ok(Some(text)) = converted else {
        return -1;
    };
    let buffer = text.into_bytes().into_boxed_slice();
    // SAFETY: writable out-parameters (checked above); the buffer comes back
    // through `release` with its length.
    unsafe {
        *out_size = buffer.len();
        *out = Box::into_raw(buffer).cast();
    }
    0
}

/// # Safety
/// `data` and `size` must come from one successful `to_utf8`.
unsafe extern "C" fn release(data: *mut u8, size: usize) {
    if !data.is_null() {
        // SAFETY: as documented.
        drop(unsafe { Box::from_raw(std::ptr::slice_from_raw_parts_mut(data, size)) });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ascii_and_utf8_are_kept() {
        assert_eq!(to_utf8(b"Pokemon", None).as_deref(), Some("Pokemon"));
        let text = "Pokémon Infinite Fusion";
        assert_eq!(to_utf8(text.as_bytes(), None).as_deref(), Some(text));
    }

    #[test]
    fn a_shift_jis_title_is_recognised() {
        // "ポケットモンスター" ("Pocket Monsters") in Shift_JIS, as an old
        // Japanese Game.ini stores its title.
        let title = "ポケットモンスター　ゆめのせかい";
        let (sjis, _, _) = encoding_rs::SHIFT_JIS.encode(title);
        assert!(std::str::from_utf8(&sjis).is_err(), "not UTF-8 by accident");
        assert_eq!(to_utf8(&sjis, None).as_deref(), Some(title));
    }

    #[test]
    fn short_latin_and_cyrillic_titles_are_not_taken_for_japanese() {
        for title in ["Café", "Überspiel", "Señor RPG", "Ærø"] {
            let (latin, _, _) = encoding_rs::WINDOWS_1252.encode(title);
            assert_eq!(to_utf8(&latin, None).as_deref(), Some(title), "{title}");
        }
        let title = "Приключение в лесу";
        let (cyrillic, _, _) = encoding_rs::WINDOWS_1251.encode(title);
        assert_eq!(to_utf8(&cyrillic, None).as_deref(), Some(title));
    }

    #[test]
    fn a_latin1_json_is_recognised() {
        let text = "{\"windowTitle\": \"Café crème à Noël\"}";
        let (latin, _, _) = encoding_rs::WINDOWS_1252.encode(text);
        assert_eq!(to_utf8(&latin, None).as_deref(), Some(text));
    }

    #[test]
    fn font_names_in_utf16_and_utf32_convert_strictly() {
        let name = "MS ゴシック";
        let utf16: Vec<u8> = name.encode_utf16().flat_map(u16::to_be_bytes).collect();
        assert_eq!(to_utf8(&utf16, Some("UTF-16BE")).as_deref(), Some(name));
        let utf32: Vec<u8> = name
            .chars()
            .flat_map(|c| (c as u32).to_be_bytes())
            .collect();
        assert_eq!(to_utf8(&utf32, Some("UTF-32BE")).as_deref(), Some(name));
        assert_eq!(to_utf8(&utf32[..5], Some("UTF-32BE")), None, "truncated");
        assert_eq!(
            to_utf8(&[0xD8, 0x00], Some("UTF-16BE")),
            None,
            "lone surrogate"
        );
        assert_eq!(to_utf8(b"x", Some("no-such-encoding")), None);
    }

    #[test]
    fn the_c_entry_point_hands_over_and_takes_back_the_text() {
        let (sjis, _, _) = encoding_rs::SHIFT_JIS.encode("ゲーム");
        let (mut out, mut size) = (std::ptr::null_mut(), 0);
        // SAFETY: valid input and out-parameters; released once.
        unsafe {
            assert_eq!(
                c_to_utf8(
                    sjis.as_ptr(),
                    sjis.len(),
                    std::ptr::null(),
                    &mut out,
                    &mut size
                ),
                0
            );
            assert_eq!(std::slice::from_raw_parts(out, size), "ゲーム".as_bytes());
            release(out, size);
            let bad = c"UTF-32BE";
            assert_eq!(
                c_to_utf8(b"abc".as_ptr(), 3, bad.as_ptr(), &mut out, &mut size),
                -1
            );
        }
    }
}
