//! The key-binding file (`keybindings.mkxp<RGSS version>`).
//!
//! Mirrors `readBindings` / `writeBindings` / `verifyDesc` in keybindings.cpp:
//! a header of three native-endian `u32` (format version 3, RGSS version,
//! count) and then `count` `BindingDesc` records as the C++ struct lies in
//! memory, 16 bytes each:
//!
//! | offset | field                                   |
//! |--------|-----------------------------------------|
//! | 0      | `SourceType` (0 invalid, 1 key, 2 pad button, 3 pad axis) |
//! | 4      | scancode / pad button / pad axis        |
//! | 8      | axis direction (0 negative, 1 positive), pad axes only |
//! | 12     | target `Input::ButtonCode`              |
//!
//! A file that is missing, from another format or RGSS version, longer than
//! 1024 records or with one record `verifyDesc` refuses is not used, and the
//! defaults apply. Unlike the C++ this also refuses pad buttons and axes beyond
//! the code tables (the C++ accepted them and read past its arrays).

use std::fs;
use std::io;
use std::path::Path;

use crate::button::ButtonCode;
use crate::codes::pad::{AXIS_COUNT, BUTTON_COUNT};
use crate::keybindings::{AxisDir, BindingDesc, SourceDesc, default_bindings};
use crate::scancode::NUM_SCANCODES;

/// `FORMAT_VER` in keybindings.cpp.
pub const FORMAT_VERSION: u32 = 3;

/// `Arbitrary max value` in readBindings.
const MAX_RECORDS: u32 = 1024;

const RECORD: usize = 16;
const HEADER: usize = 12;

/// The file's name in `dir`. `buildPath` in the C++ glued the two strings
/// together, which assumed a data path ending in `/`; the engine normalises
/// that slash away, so upstream wrote `<dir>keybindings.mkxp1` next to the
/// folder instead of into it. Here the file goes into `dir`.
pub fn binding_path(dir: &str, rgss_version: u32) -> String {
    let dir = dir.trim_end_matches('/');
    format!("{dir}/keybindings.mkxp{rgss_version}")
}

/// Targets `verifyDesc` accepts.
fn verified_target(target: i32) -> Option<ButtonCode> {
    matches!(target, 0 | 2 | 4 | 6 | 8 | 11..=18 | 21..=23 | 25..=29).then_some(ButtonCode(target))
}

fn int(bytes: &[u8], at: usize) -> i32 {
    i32::from_ne_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
}

/// One record, or `None` when `verifyDesc` (and the bounds above) refuse it.
fn record(bytes: &[u8]) -> Option<BindingDesc> {
    let target = verified_target(int(bytes, 12))?;
    let source = match int(bytes, 0) {
        0 => SourceDesc::Invalid,
        1 => {
            let scan = u16::try_from(int(bytes, 4)).ok()?;
            (usize::from(scan) < NUM_SCANCODES).then_some(SourceDesc::Key(scan))?
        }
        2 => {
            let button = u8::try_from(int(bytes, 4)).ok()?;
            (usize::from(button) < BUTTON_COUNT).then_some(SourceDesc::ControllerButton(button))?
        }
        3 => {
            let axis = u8::try_from(int(bytes, 4)).ok()?;
            let dir = match int(bytes, 8) {
                0 => AxisDir::Negative,
                1 => AxisDir::Positive,
                _ => return None,
            };
            (usize::from(axis) < AXIS_COUNT).then_some(SourceDesc::ControllerAxis { axis, dir })?
        }
        _ => return None,
    };
    Some(BindingDesc { source, target })
}

/// Parses a binding file's bytes; `None` when it must not be used.
pub fn parse_bindings(bytes: &[u8], rgss_version: u32) -> Option<Vec<BindingDesc>> {
    if bytes.len() < HEADER {
        return None;
    }
    let header =
        |i: usize| u32::from_ne_bytes([bytes[i], bytes[i + 1], bytes[i + 2], bytes[i + 3]]);
    if header(0) != FORMAT_VERSION || header(4) != rgss_version || header(8) > MAX_RECORDS {
        return None;
    }
    let count = header(8) as usize;
    let body = bytes.get(HEADER..HEADER + count * RECORD)?;
    let (records, _) = body.as_chunks::<RECORD>();
    records.iter().map(|r| record(r)).collect()
}

/// The bindings of `dir` for this RGSS version, or the defaults
/// (`loadBindings`).
pub fn load_bindings(dir: &str, rgss_version: u32) -> Vec<BindingDesc> {
    if !dir.is_empty()
        && let Ok(bytes) = fs::read(binding_path(dir, rgss_version))
        && let Some(bindings) = parse_bindings(&bytes, rgss_version)
    {
        return bindings;
    }
    default_bindings(rgss_version)
}

/// The file's bytes for `bindings` (`writeBindings`).
pub fn encode_bindings(bindings: &[BindingDesc], rgss_version: u32) -> Vec<u8> {
    let mut out = Vec::with_capacity(HEADER + bindings.len() * RECORD);
    out.extend_from_slice(&FORMAT_VERSION.to_ne_bytes());
    out.extend_from_slice(&rgss_version.to_ne_bytes());
    out.extend_from_slice(&(bindings.len() as u32).to_ne_bytes());
    for binding in bindings {
        let (kind, code, dir) = match binding.source {
            SourceDesc::Invalid => (0, 0, 0),
            SourceDesc::Key(scan) => (1, i32::from(scan), 0),
            SourceDesc::ControllerButton(button) => (2, i32::from(button), 0),
            SourceDesc::ControllerAxis { axis, dir } => {
                (3, i32::from(axis), i32::from(dir == AxisDir::Positive))
            }
        };
        for value in [kind, code, dir, binding.target.0] {
            out.extend_from_slice(&value.to_ne_bytes());
        }
    }
    out
}

/// Writes the binding file into `dir` (`storeBindings`). An empty `dir`
/// writes nothing, as the C++ did.
pub fn store_bindings(dir: &str, rgss_version: u32, bindings: &[BindingDesc]) -> io::Result<()> {
    if dir.is_empty() {
        return Err(io::Error::new(io::ErrorKind::NotFound, "no data directory"));
    }
    let path = binding_path(dir, rgss_version);
    let temporary = format!("{path}.tmp");
    fs::write(&temporary, encode_bindings(bindings, rgss_version))?;
    fs::rename(&temporary, Path::new(&path))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> String {
        let dir = std::env::temp_dir().join(format!("susanoo-bind-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir.display().to_string()
    }

    #[test]
    fn a_stored_file_loads_back() {
        let dir = temp_dir("roundtrip");
        let mut bindings = default_bindings(1);
        bindings.push(BindingDesc::key(4, ButtonCode::F5)); // A key -> F5
        bindings.push(BindingDesc::pad_axis(5, AxisDir::Positive, ButtonCode::R));
        store_bindings(&dir, 1, &bindings).unwrap();
        assert_eq!(load_bindings(&dir, 1), bindings);
        // Another RGSS version has its own file: the defaults apply.
        assert_eq!(load_bindings(&dir, 3), default_bindings(3));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_file_goes_into_the_data_folder_with_or_without_a_slash() {
        assert_eq!(
            binding_path("/data/game", 1),
            "/data/game/keybindings.mkxp1"
        );
        assert_eq!(
            binding_path("/data/game/", 3),
            "/data/game/keybindings.mkxp3"
        );
    }

    #[test]
    fn records_have_the_cpp_layout() {
        let bytes = encode_bindings(
            &[BindingDesc::pad_axis(
                1,
                AxisDir::Positive,
                ButtonCode::DOWN,
            )],
            2,
        );
        assert_eq!(bytes.len(), 12 + 16);
        let words: Vec<i32> = bytes.as_chunks::<4>().0.iter().map(|w| int(w, 0)).collect();
        assert_eq!(words, vec![3, 2, 1, 3, 1, 1, 2]);
    }

    #[test]
    fn a_bad_file_falls_back_to_the_defaults() {
        let good = encode_bindings(&[BindingDesc::key(4, ButtonCode::A)], 1);
        assert!(parse_bindings(&good, 1).is_some());

        let mut wrong_version = good.clone();
        wrong_version[0] = 2;
        let mut bad_target = good.clone();
        bad_target[24] = 38; // MouseLeft: not bindable
        let mut bad_scan = good.clone();
        bad_scan[16..20].copy_from_slice(&600i32.to_ne_bytes());
        let mut bad_button = encode_bindings(&[BindingDesc::pad_button(0, ButtonCode::A)], 1);
        bad_button[16..20].copy_from_slice(&99i32.to_ne_bytes());
        let mut too_many = good.clone();
        too_many[8..12].copy_from_slice(&2000u32.to_ne_bytes());
        let truncated = &good[..good.len() - 1];

        for (name, bytes) in [
            ("format", &wrong_version[..]),
            ("target", &bad_target),
            ("scancode", &bad_scan),
            ("pad button", &bad_button),
            ("count", &too_many),
            ("truncated", truncated),
            ("empty", &[][..]),
        ] {
            assert_eq!(parse_bindings(bytes, 1), None, "{name}");
        }
        assert_eq!(parse_bindings(&good, 3), None, "other RGSS version");
        assert_eq!(
            load_bindings("", 1),
            default_bindings(1),
            "no data directory"
        );
    }
}
