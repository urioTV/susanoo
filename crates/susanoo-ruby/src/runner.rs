//! The engine's script runner: `Scripts.rxdata` through zlib, the sections and
//! their names, the preload/custom/postload scripts, the Reset loop and the
//! backtrace a failed script prints and shows.
//!
//! `runtime/mkxp-z/binding/ruby-bootstrap.cpp` kept it from the beginning
//! (`runRMXPScripts`, `runCustomScript`, `runPostloadScripts`, `showExc`); the
//! Ruby surface the engine defines and every class a game sees are Rust's
//! already, and this file is the runner itself. It is reached from
//! `MkxpzHostRuby::runVm` (`crates/susanoo-app/src/ruby_host.rs`), after the VM
//! (`vm.rs`) and the classes are up, and from
//! `MkxpzHostRuby::runPostloadScripts`, which the engine's `rgss_main` entry
//! reaches through `MkxpzEngineRubyModule::runPostloadScripts`.
//!
//! The rules are the C++'s, fact by fact. `tests/runner/README.md` is the
//! referee and `tests/runner/baseline/` the dump a port may not change:
//!
//! - `$RGSS_SCRIPTS` is the array `Marshal.load` returned (the engine's own
//!   loader tags every string UTF-8), set before the decoding loop; the decoded
//!   source goes into element `[3]` of each entry, `[0]`, `[1]`, `[2]` and any
//!   tail element are left alone.
//! - the sections are `[id, name, deflated source]`; an entry that is not an
//!   array is skipped by the decode loop. The source is inflated with zlib into
//!   a buffer that starts at 0x1000 bytes and doubles while it is too small; a
//!   stream that does not inflate stops the decoding with a message.
//! - a section is evaluated as `topSelf.eval(source, nil, fname)` — `self` is
//!   `nil` in RGSS1 and the main object in RGSS2/3 — with `fname` the array
//!   index and the section's name (`"%03ld:%s"`, or `Section%03ld` / `{%04ld}`
//!   when `useScriptNames` is off).
//! - the preload scripts run after every section is decoded and before section
//!   0, each a plain eval of the configured path; an exception from one stops
//!   the run (the `$!` test after the preloads). The custom script replaces the
//!   runner entirely, and the postload scripts belong to `rgss_main`.
//! - the section loop repeats while `$!` is exactly the engine's `Reset`, after
//!   `Audio.__reset__; Graphics.__reset__;`. A successful pass leaves `$!` as it
//!   was, so a game sees the previous pass's `Reset`. Only `SystemExit` (or any
//!   other exception) leaves the loop.
//! - a script that ends in an exception prints the backtrace with `Debug()` and
//!   shows `Script '<name>' line <n>: <Class> occurred.` in the message box,
//!   where `<name>` is the section's name (found by its `fname` in the map the
//!   runner filled) and not its `__FILE__`.
//!
//! What this file cannot do the way the C++ did, and why:
//!
//! - the runner is called from C++ *outside* any `rb_protect` of its own, so
//!   every Ruby call here goes through `magnus`, which catches the exception and
//!   returns it as an error. `magnus` also puts `$!` back to the value the
//!   protected call started with; the C++ `rb_protect` left the raised exception
//!   there. The runner therefore sets `$!` itself ([`set_errinfo`]) after every
//!   failed eval, and [`process_reset`] uses Ruby's own
//!   `rb_eval_string_protect`, so a pass sees the previous pass's `Reset` as the
//!   C++ one did.
//! - the C++ truncated a section name at 511 bytes and then read `len` bytes
//!   anyway (a buffer over-read); a name is truncated here.
//! - an entry that is not an array, or a `[3]` that is not a String, was
//!   undefined behaviour in the C++ (a NULL `RSTRING_PTR`); it is skipped here.
//! - a zlib stream that needs more than 1 GiB was an allocation failure in the
//!   C++ (the buffer doubled until the allocator gave up); it is a decode error
//!   here.
//!
//! None of those is observable in `tests/runner/` (the README lists them as
//! deliberately uncovered), and `tests/runner/check.sh` leaves every baseline
//! unchanged.

use std::collections::HashMap;
use std::ffi::{CString, c_int};

use magnus::prelude::*;
use magnus::rb_sys::{AsRawValue, FromRawValue};
use magnus::{Error, RArray, RString, Ruby, Value};
use rb_sys::VALUE;

use crate::host::until_nul;
use crate::{binding, engine_module, exceptions, filesystem};

/// The size the C++ `decodeBuffer` started at.
const FIRST_DECODE_BUFFER: usize = 0x1000;

/// The largest decode buffer this runner will grow to. The C++ doubled until
/// `std::string` threw; a stream that does not fit is reported instead.
const MAX_DECODE_BUFFER: usize = 1 << 30;

/// The configuration the runner needs, copied from the engine's
/// `MkxpzRunnerScripts` (the old host ABI) for the duration of the call. The
/// engine's `Config` keeps the strings; this is the copy a Rust caller owns.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Scripts {
    /// `Config::game.scripts`: the game's script pack (`Data/Scripts.rxdata`).
    pub script_pack: Vec<u8>,
    /// `Config::customScript`: replaces the runner when not empty.
    pub custom_script: Vec<u8>,
    /// `Config::useScriptNames`: the section's `__FILE__` is `"%03ld:%s"` or
    /// the `SCRIPT_SECTION_FMT` form.
    pub use_script_names: bool,
    /// `Config::preloadScripts`, in the configured order.
    pub preload_scripts: Vec<Vec<u8>>,
    /// `Config::postloadScripts`, in the configured order.
    pub postload_scripts: Vec<Vec<u8>>,
}

/// The engine's `rqTerm`: whether the host asked the game to stop.
pub type Terminated<'a> = &'a dyn Fn() -> bool;

/// The runner (`mriBindingExecute`'s work after the VM is up): the custom
/// script or the game's sections, then the backtrace of what ended in an error.
pub fn run(ruby: &Ruby, scripts: &Scripts, terminated: Terminated<'_>) -> Result<(), Error> {
    let top_self = top_self(ruby)?;
    let mut script_names = HashMap::new();
    if scripts.custom_script.is_empty() {
        run_rmxp_scripts(ruby, top_self, scripts, terminated, &mut script_names)?;
    } else {
        run_custom_script(ruby, top_self, &scripts.custom_script);
    }
    // `rb_errinfo()`: the engine's `mriBindingExecute` showed everything but a
    // SystemExit (the one exception that leaves the Reset loop on purpose).
    if let Some(exception) = errinfo()
        && !is_kind_of(exception, unsafe { rb_sys::rb_eSystemExit })
    {
        show_exception(ruby, exception, &script_names)?;
        #[cfg(target_os = "wasi")]
        if let Some(exception) = magnus::Exception::from_value(exception) {
            // The guest has no native message box. Also report the error to
            // the stepping host, which owns the UI and shutdown status.
            return Err(exception.into());
        }
    }
    Ok(())
}

/// `runPostloadScripts`: the configuration's postload scripts, in order, before
/// `rgss_main` runs its block. Each is a plain eval of the configured path, and
/// a stop request ends the list.
pub fn run_postload(
    ruby: &Ruby,
    scripts: &Scripts,
    terminated: Terminated<'_>,
) -> Result<(), Error> {
    let top_self = top_self(ruby)?;
    for path in &scripts.postload_scripts {
        if terminated() {
            break;
        }
        run_custom_script(ruby, top_self, path);
    }
    Ok(())
}

/// `topSelf = rgssVer == 1 ? Qnil : rb_eval_string("self")`: RGSS1 scripts run
/// with `nil` as `self`, RGSS2/3 with Ruby's main object.
fn top_self(ruby: &Ruby) -> Result<Value, Error> {
    if engine_module::rgss_version(ruby)? == 1 {
        Ok(ruby.qnil().as_value())
    } else {
        ruby.eval::<Value>("self")
    }
}

/// `runRMXPScripts`: the game's script pack, decoded, preloaded, run, and run
/// again while a section raises `Reset`.
fn run_rmxp_scripts(
    ruby: &Ruby,
    top_self: Value,
    scripts: &Scripts,
    terminated: Terminated<'_>,
    script_names: &mut HashMap<Vec<u8>, Vec<u8>>,
) -> Result<(), Error> {
    let table = engine_module::engine(ruby)?;
    let rgss_version = engine_module::rgss_version(ruby)?;
    let script_pack = &scripts.script_pack;

    if script_pack.is_empty() {
        return engine_module::show_message(
            ruby,
            b"No script file has been specified. Check the game's INI and try again.",
        );
    }
    let pack_name = c_text(script_pack);
    if unsafe { (table.file_exists)(pack_name.as_ptr()) } == 0 {
        let mut message = b"Unable to load scripts from '".to_vec();
        message.extend_from_slice(script_pack);
        message.push(b'\'');
        return engine_module::show_message(ruby, &message);
    }

    // kernelLoadDataInt(scriptPack, false, false): the whole file through the
    // engine's file system, then the engine's own Marshal.load.
    let script_array = match filesystem::load_data(ruby, script_pack, false) {
        Ok(value) => value,
        Err(error) => {
            let message = exception_message(error).unwrap_or_default();
            let mut text = b"Failed to read script data: ".to_vec();
            text.extend_from_slice(&message);
            return engine_module::show_message(ruby, &text);
        }
    };
    let Some(script_array) = RArray::from_value(script_array) else {
        return engine_module::show_message(ruby, b"Failed to read script data");
    };
    // rb_gv_set("$RGSS_SCRIPTS", scriptArray): a global assignment, which
    // cannot raise.
    unsafe { rb_sys::rb_gv_set(c"$RGSS_SCRIPTS".as_ptr(), script_array.as_raw()) };

    let script_count = script_array.len();

    // The decode loop: every section's deflated source becomes its `[3]`.
    for index in 0..script_count {
        let Ok(script) = script_array.entry::<Value>(index as isize) else {
            continue;
        };
        let Some(script) = RArray::from_value(script) else {
            continue;
        };
        let script_name = c_string_value(script, 1);
        let source = string_bytes(script, 2);
        match decode_script(&source) {
            Ok(decoded) => {
                // rb_utf8_str_new_cstr: a C string, so up to the first NUL.
                let decoded = engine_module::utf8_str(ruby, until_nul(&decoded));
                script.store(3, decoded)?;
            }
            Err(_) => {
                let mut message = format!("Error decoding script {index}: '").into_bytes();
                message.extend_from_slice(&script_name);
                message.push(b'\'');
                message.truncate(255);
                // `showMsg(buffer); break;`: the C++ left the decoding and ran
                // the preloads and the section loop without a `[3]` (both
                // unreachable behind the box, which does not close).
                engine_module::show_message(ruby, &message)?;
                break;
            }
        }
    }

    // The preload scripts: after every section is decoded, before section 0.
    for path in &scripts.preload_scripts {
        if terminated() {
            break;
        }
        run_custom_script(ruby, top_self, path);
    }
    // `VALUE exc = rb_gv_get("$!"); if (exc != Qnil) return;`
    if errinfo().is_some() {
        return Ok(());
    }

    // The section loop: everything again while `$!` is exactly the engine's
    // `Reset`, after Audio and Graphics forgot their state.
    let reset_class = exceptions::raw(exceptions::RESET);
    loop {
        for index in 0..script_count {
            if terminated() {
                break;
            }
            let Ok(script) = script_array.entry::<Value>(index as isize) else {
                continue;
            };
            let Some(script) = RArray::from_value(script) else {
                continue;
            };
            let Some(decoded) = script.entry::<Value>(3).ok().and_then(RString::from_value) else {
                continue;
            };
            let source = unsafe { decoded.as_slice() }.to_vec();
            let script_name = c_string_value(script, 1);
            let fname = section_fname(index, &script_name, scripts.use_script_names, rgss_version);
            // `btData.scriptNames.insert(fname, scriptName)`, before the eval:
            // the box shows the section's name, not its `__FILE__`.
            script_names
                .entry(fname.clone())
                .or_insert_with(|| script_name.clone());
            if eval_string(ruby, top_self, &source, &fname).is_err() {
                break;
            }
        }

        let Some(exception) = errinfo() else { break };
        if exception.class().as_raw() != reset_class {
            break;
        }
        if process_reset() {
            break;
        }
    }
    Ok(())
}

/// `runCustomScript`: a configured script, read through the engine's file
/// system and evaluated as it is. A missing file shows the C++ message.
fn run_custom_script(ruby: &Ruby, top_self: Value, filename: &[u8]) {
    let source = match filesystem::load_data(ruby, filename, true) {
        // The C++ `readFileStream` gave an empty string for an empty file.
        Ok(value) => value_bytes_or_empty(value),
        Err(_) => {
            let mut message = b"Unable to open '".to_vec();
            message.extend_from_slice(filename);
            message.push(b'\'');
            let _ = engine_module::show_message(ruby, &message);
            return;
        }
    };
    let _ = eval_string(ruby, top_self, &source, filename);
}

/// `evalString`: `topSelf.eval(source, nil, filename)`, protected. On a raise
/// the exception becomes `$!`, as the C++ `rb_protect` left it (magnus puts the
/// previous value back).
fn eval_string(
    ruby: &Ruby,
    top_self: Value,
    source: &[u8],
    filename: &[u8],
) -> Result<Value, Error> {
    let string = engine_module::utf8_str(ruby, source).as_value();
    let fname = engine_module::utf8_str(ruby, filename).as_value();
    match top_self.funcall("eval", (string, ruby.qnil().as_value(), fname)) {
        Ok(value) => Ok(value),
        Err(error) => {
            set_errinfo(&error);
            Err(error)
        }
    }
}

/// `processReset`: `Audio.__reset__; Graphics.__reset__;`, protected by Ruby
/// itself (no Rust frame under the jump), leaving a raise in `$!` as the C++
/// did. `true` when it raised, which ends the Reset loop.
fn process_reset() -> bool {
    let text = c"Audio.__reset__; Graphics.__reset__;";
    let mut state: c_int = 0;
    unsafe { rb_sys::rb_eval_string_protect(text.as_ptr(), &mut state) };
    state != 0
}

/// `$!` (`rb_errinfo`), when there is one.
fn errinfo() -> Option<Value> {
    let raw = unsafe { rb_sys::rb_errinfo() };
    if raw == rb_sys::ruby_special_consts::RUBY_Qnil as VALUE {
        None
    } else {
        Some(unsafe { Value::from_raw(raw) })
    }
}

/// Puts a caught exception back into `$!`: `rb_protect` (and magnus around it)
/// is a Ruby `rescue`, so the C++ left the exception there and the next section
/// saw it.
fn set_errinfo(error: &Error) {
    if let Some(value) = error.value() {
        unsafe { rb_sys::rb_set_errinfo(value.as_raw()) };
    }
}

/// `rb_obj_is_kind_of`.
fn is_kind_of(value: Value, class: VALUE) -> bool {
    (unsafe { rb_sys::rb_obj_is_kind_of(value.as_raw(), class) }) != 0
}

/// `showExc`: the backtrace line with `Debug()`, then the message box with the
/// section's name and line.
fn show_exception(
    ruby: &Ruby,
    exception: Value,
    script_names: &HashMap<Vec<u8>, Vec<u8>>,
) -> Result<(), Error> {
    let backtrace: Value = exception.funcall("backtrace", ())?;
    let message: Value = exception.funcall("message", ())?;
    let class_name = class_path(exception)?;
    let entries = RArray::from_value(backtrace);
    let length = entries.map(|entries| entries.len()).unwrap_or(0);
    let first = entries
        .and_then(|entries| entries.entry::<Value>(0).ok())
        .unwrap_or_else(|| ruby.qnil().as_value());

    // rb_sprintf("%" PRIsVALUE ": %" PRIsVALUE " (%" PRIsVALUE ")", ...): the
    // C string of the first backtrace entry, the exception's to_s and its class
    // path; then one "\n\tfrom ..." line per further entry, the "useless" last
    // one (the eval's own frame) left out.
    let mut text = Vec::new();
    append_value(&mut text, first)?;
    text.extend_from_slice(b": ");
    append_value(&mut text, exception)?;
    text.extend_from_slice(b" (");
    append_value(&mut text, class_name)?;
    text.push(b')');
    if length > 1 {
        let entries = entries.expect("a backtrace of more than one entry is an array");
        for index in 1..length - 1 {
            text.extend_from_slice(b"\n\tfrom ");
            append_value(&mut text, entries.entry::<Value>(index as isize)?)?;
        }
    }
    // Debug() << StringValueCStr(ds): a C string.
    engine_module::debug_bytes(ruby, until_nul(&text))?;

    // The C++ walked back over the last two colons of the first entry:
    // `fname:line:in 'method'`.
    let first = RString::from_value(first)
        .map(|string| until_nul(unsafe { string.as_slice() }).to_vec())
        .unwrap_or_default();
    let (raw_file, line) = backtrace_location(&first);
    let file = script_names.get(&raw_file).cloned().unwrap_or(raw_file);
    let class_name = c_string_bytes(class_name);
    let message = c_string_bytes(message);

    // snprintf(ms, 640, "Script '%s' line %s: %s occurred.\n\n%s", ...): every
    // part is a C string and the whole is cut at 639 bytes.
    let mut box_text = b"Script '".to_vec();
    box_text.extend_from_slice(&file);
    box_text.extend_from_slice(b"' line ");
    box_text.extend_from_slice(&line);
    box_text.extend_from_slice(b": ");
    box_text.extend_from_slice(&class_name);
    box_text.extend_from_slice(b" occurred.\n\n");
    box_text.extend_from_slice(&message);
    box_text.truncate(639);
    engine_module::show_message(ruby, &box_text)
}

/// `Scripts.rxdata`'s `[3]` name: `"%03ld:%s"` of the array index and the
/// section's name, or `Section%03ld` (RGSS1/2) / `{%04ld}` (RGSS3) when
/// `useScriptNames` is off. The C++ `snprintf` into `char buf[512]`.
fn section_fname(
    index: usize,
    script_name: &[u8],
    use_script_names: bool,
    rgss_version: i32,
) -> Vec<u8> {
    if use_script_names {
        let mut fname = format!("{index:03}:").into_bytes();
        fname.extend_from_slice(until_nul(script_name));
        fname.truncate(511);
        fname
    } else if rgss_version >= 3 {
        format!("{{{index:04}}}").into_bytes()
    } else {
        format!("Section{index:03}").into_bytes()
    }
}

/// The `fname:line:in 'method'` walk of `showExc`, on the first backtrace
/// entry (its C string): the file is what is left of the two last colons, the
/// line is between them (`char line[16]`, so 15 bytes).
fn backtrace_location(bytes: &[u8]) -> (Vec<u8>, Vec<u8>) {
    let Some(last) = bytes.iter().rposition(|byte| *byte == b':') else {
        return (Vec::new(), Vec::new());
    };
    let Some(previous) = bytes[..last].iter().rposition(|byte| *byte == b':') else {
        return (bytes.to_vec(), Vec::new());
    };
    let mut line = bytes[previous + 1..last].to_vec();
    line.truncate(15);
    (bytes[..previous].to_vec(), line)
}

/// `%` PRIsVALUE `for rb_sprintf`: a String is appended as it is, anything else
/// through `to_s` (`rb_obj_as_string`).
fn append_value(out: &mut Vec<u8>, value: Value) -> Result<(), Error> {
    let string = match RString::from_value(value) {
        Some(string) => string,
        None => value.funcall("to_s", ())?,
    };
    out.extend_from_slice(unsafe { string.as_slice() });
    Ok(())
}

/// `rb_class_path(rb_obj_class(exc))`: the name the box shows (`RuntimeError`).
fn class_path(value: Value) -> Result<Value, Error> {
    let class = unsafe { rb_sys::rb_obj_class(value.as_raw()) };
    binding::protect_raw(|| unsafe { rb_sys::rb_class_path(class) })
}

/// The bytes of one entry of a script array, up to the first NUL: what the C++
/// read with `RSTRING_PTR`. Anything that is not a String is empty here.
fn c_string_value(array: RArray, index: isize) -> Vec<u8> {
    match array.entry::<Value>(index) {
        Ok(value) => c_string_bytes(value),
        Err(_) => Vec::new(),
    }
}

/// The whole contents of one entry of a script array; empty for anything that
/// is not a String.
fn string_bytes(array: RArray, index: isize) -> Vec<u8> {
    array
        .entry::<Value>(index)
        .ok()
        .and_then(RString::from_value)
        .map(|string| unsafe { string.as_slice() }.to_vec())
        .unwrap_or_default()
}

/// A value as a C string (up to the first NUL).
fn c_string_bytes(value: Value) -> Vec<u8> {
    RString::from_value(value)
        .map(|string| until_nul(unsafe { string.as_slice() }).to_vec())
        .unwrap_or_default()
}

/// A Rust string as a C string for the engine: cut at the first NUL, as every
/// call of its tables receives it.
fn c_text(bytes: &[u8]) -> CString {
    CString::new(until_nul(bytes)).expect("no NUL left in the middle")
}

/// The message of a caught exception (`Kernel#message`), for the "Failed to
/// read script data" line.
fn exception_message(error: Error) -> Option<Vec<u8>> {
    let value = error.value()?;
    let message: Value = value.funcall("message", ()).ok()?;
    let message = RString::from_value(message)?;
    Some(unsafe { message.as_slice() }.to_vec())
}

/// What `uncompress` did with a section's source.
enum DecodeError {
    /// The stream does not inflate (`Z_DATA_ERROR`), or ends early.
    Data,
    /// The output needs more than [`MAX_DECODE_BUFFER`] bytes.
    TooLarge,
}

/// `uncompress` in the C++ loop: a buffer of 0x1000 bytes, doubled while zlib
/// says it is too small.
fn decode_script(source: &[u8]) -> Result<Vec<u8>, DecodeError> {
    let mut size = FIRST_DECODE_BUFFER;
    loop {
        let mut out = vec![0u8; size];
        match inflate(source, &mut out) {
            Ok(written) => {
                out.truncate(written);
                return Ok(out);
            }
            Err(DecodeError::Data) => return Err(DecodeError::Data),
            Err(DecodeError::TooLarge) => {
                if size >= MAX_DECODE_BUFFER {
                    return Err(DecodeError::TooLarge);
                }
                size *= 2;
            }
        }
    }
}

/// One `uncompress` attempt: a zlib stream (`Decompress::new(true)`).
fn inflate(source: &[u8], out: &mut [u8]) -> Result<usize, DecodeError> {
    let mut decoder = flate2::Decompress::new(true);
    match decoder.decompress(source, out, flate2::FlushDecompress::Finish) {
        Ok(flate2::Status::StreamEnd) => Ok(decoder.total_out() as usize),
        // All the input is consumed and the stream has not ended: the source is
        // truncated or not zlib at all (zlib's own `uncompress` calls that
        // Z_DATA_ERROR too).
        Ok(_) if decoder.total_in() as usize >= source.len() => Err(DecodeError::Data),
        Ok(_) => Err(DecodeError::TooLarge),
        Err(_) => Err(DecodeError::Data),
    }
}

/// The bytes of a Ruby value as a `String` would give them: `nil` (the empty
/// file `readPort` answers) is empty, anything else is its `to_s`.
fn value_bytes_or_empty(value: Value) -> Vec<u8> {
    RString::from_value(value)
        .map(|string| unsafe { string.as_slice() }.to_vec())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `%03ld:%s` of the array index, or the RGSS1/2 and RGSS3 forms.
    #[test]
    fn section_names_are_the_cpp_formats() {
        assert_eq!(section_fname(7, b"First", true, 1), b"007:First".to_vec());
        assert_eq!(section_fname(7, b"First", false, 1), b"Section007".to_vec());
        assert_eq!(section_fname(7, b"First", false, 3), b"{0007}".to_vec());
        // The C-string semantics of `%s`: the name stops at its first NUL.
        assert_eq!(section_fname(1, b"Na\0me", true, 1), b"001:Na".to_vec());
        // `snprintf` into `char buf[512]`: at most 511 bytes.
        let long = vec![b'x'; 600];
        assert_eq!(section_fname(1, &long, true, 1).len(), 511);
    }

    /// The two last colons of `fname:line:in 'method'`; a name with a colon in
    /// it still gives the whole name, because the line's colon is the last one.
    #[test]
    fn the_backtrace_line_is_read_like_show_exc() {
        let (file, line) = backtrace_location(b"003:Broken:2:in `<main>'");
        assert_eq!(file, b"003:Broken".to_vec());
        assert_eq!(line, b"2".to_vec());
        let (file, line) = backtrace_location(b"003:\xe8\xa7\xa3\xe6\x9e\x90: Broken:12:in `x'");
        assert_eq!(file, b"003:\xe8\xa7\xa3\xe6\x9e\x90: Broken".to_vec());
        assert_eq!(line, b"12".to_vec());
        // Fewer than two colons: no location, which the C++ could not parse
        // either (and the fixtures never produce one).
        let (file, line) = backtrace_location(b"no colons");
        assert!(file.is_empty() && line.is_empty());
    }

    /// The decode loop: a small buffer grows, and junk, an empty source or a
    /// truncated stream are errors (the C++ `uncompress`'s Z_DATA_ERROR).
    #[test]
    fn a_section_source_inflates_like_uncompress() {
        use std::io::Write as _;
        let deflate = |source: &[u8]| {
            let mut encoder =
                flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
            encoder.write_all(source).unwrap();
            encoder.finish().unwrap()
        };
        assert_eq!(
            decode_script(&deflate(b"# Alpha\n")).ok().unwrap(),
            b"# Alpha\n".to_vec()
        );
        // Much more than the first 0x1000 bytes: the buffer doubles.
        let source = vec![b'x'; 0x4000];
        let deflated = deflate(&source);
        assert_eq!(decode_script(&deflated).ok().unwrap().len(), 0x4000);

        assert!(decode_script(b"not zlib").is_err());
        assert!(decode_script(b"").is_err());
        assert!(decode_script(&deflated[..deflated.len() / 2]).is_err());
    }
}
