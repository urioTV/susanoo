//! `FileInt`, `Kernel.load_data`, `Kernel.save_data` and the `Marshal.load` that
//! makes every string it returns UTF-8: the methods of
//! `runtime/mkxp-z/binding/filesystem-binding.cpp`, written in Rust.
//!
//! The game's files are the host's. A `FileInt` holds the host's file handle
//! (`MkxpzHostVfs`), opened through the engine's name normalisation, and reads,
//! seeks and closes through the same table.
//!
//! The game's **saves** are not: the stock RGSS save screens and
//! `Kernel.save_data`/`load_data` name a save with one bare file name
//! (`Save1.rxdata`, `Save2.rvdata`, `Save3.rvdata2`), and Ruby's own `File.open`
//! writes such a name into the working directory, which the engine makes the
//! game's folder. The save overlay below takes those names over: they mean the
//! game's app-owned data directory (`System.data_directory`, the per-game save
//! directory the host names), never the game's folder. Everything else — the
//! packaged game data, other relative names, absolute paths — is untouched.
//! `docs/saves.md` is the referee: the names, what is covered, and the gaps.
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
//!   unmarshals it unless `raw`; the handle is closed in both cases. A save name
//!   the save root holds is read from there first; the engine's VFS is the
//!   fallback, so packaged data and saves from earlier versions still load.
//! - `Kernel.save_data(obj, name)`: `Marshal.dump(obj, File.open(name, "wb"))`,
//!   then `IO#close`. A save name writes into the save root.
//! - `Marshal.load(port)`: the built-in `load`, kept as `_mkxp_load_alias`, with
//!   a proc that re-tags every binary string as UTF-8 as it is read.

use std::cell::RefCell;
use std::ffi::{CString, c_int, c_long, c_void};
use std::path::{Path, PathBuf};

use magnus::rb_sys::{AsRawValue, FromRawValue};
use magnus::typed_data::Obj;
use magnus::{
    DataTypeFunctions, Error, Module, RArray, RClass, RHash, RModule, RString, Ruby, TypedData,
    Value, block::Proc, function, method, prelude::*,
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
    // A save the save root holds is read from there; everything else is the
    // engine's file system, as it always was.
    if let Some(file) = save_file(ruby, host::until_nul(path)) {
        let data: Value = ruby
            .class_file()
            .funcall(ALIAS_BINREAD, (path_value(ruby, &file),))?;
        if raw {
            return Ok(data);
        }
        let marshal: RModule = ruby.class_object().const_get("Marshal")?;
        return marshal.funcall("load", (data,));
    }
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

// --- the save overlay ----------------------------------------------------------
//
// The stock RGSS save screens open their saves with Ruby's own `File` and a bare
// name (XP's `Scene_Save` writes `Save1.rxdata` with `File.open(name, "wb")` and
// `Marshal.dump`), and their data managers ask `Dir.glob` for the save files
// (`Save*.rvdata2`). Those names are taken over here; nothing else is. A name is
// a save name when it is one path component with an RPG Maker save extension
// ([`SAVE_EXTENSIONS`]).
//
// The save root is `System.data_directory` (the per-game data directory the
// host names, already the save directory under PokeDaisy and libretro), never the
// game's working directory: a data directory that is the game's folder, one
// inside it, or a relative one is refused, and every method then behaves exactly
// as it did before this overlay.
//
// A read prefers the save root only when it holds a regular file of that name;
// otherwise Ruby's own answer stands, so packaged data, a game's own files and
// saves an earlier version left in the game's folder still load (and are never
// moved or deleted). A write of a save name always goes to the save root.

/// The extensions RPG Maker gives a save file.
const SAVE_EXTENSIONS: [&[u8]; 3] = [b".rxdata", b".rvdata", b".rvdata2"];

/// The names each overridden method keeps Ruby's own one under. File and
/// FileTest both have `exist?`; the two live on different classes, so the same
/// alias name is safe.
const ALIAS_OPEN: &str = "__susanoo_open";
const ALIAS_NEW: &str = "__susanoo_new";
const ALIAS_EXIST: &str = "__susanoo_exist";
const ALIAS_FILE: &str = "__susanoo_file";
const ALIAS_MTIME: &str = "__susanoo_mtime";
const ALIAS_DELETE: &str = "__susanoo_delete";
const ALIAS_BINREAD: &str = "__susanoo_binread";
const ALIAS_GLOB: &str = "__susanoo_glob";

/// A save name: one path component, no separator, no `.`/`..`, no NUL, and an
/// RPG Maker save extension with a name in front of it.
fn save_name(name: &[u8]) -> Option<&[u8]> {
    if name.is_empty() || name == b"." || name == b".." {
        return None;
    }
    if name.contains(&0) || name.contains(&b'/') || name.contains(&b'\\') {
        return None;
    }
    let is_save = SAVE_EXTENSIONS
        .iter()
        .any(|extension| name.len() > extension.len() && name.ends_with(extension));
    is_save.then_some(name)
}

/// A byte name as a path. Ruby names are bytes; on a Unix host that is the file
/// name exactly, elsewhere the name must be UTF-8.
fn name_path(name: &[u8]) -> Option<PathBuf> {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        Some(PathBuf::from(std::ffi::OsStr::from_bytes(name)))
    }
    #[cfg(not(unix))]
    {
        std::str::from_utf8(name).ok().map(PathBuf::from)
    }
}

/// The bytes of a path, for a Ruby String (`File.open`'s argument).
fn path_value(ruby: &Ruby, path: &Path) -> RString {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        ruby.str_from_slice(path.as_os_str().as_bytes())
    }
    #[cfg(not(unix))]
    {
        ruby.str_new(&path.to_string_lossy())
    }
}

/// `System.data_directory`: the game's app-owned save root, absolute and
/// canonical, or `None` when the host named none, named a relative one, or named
/// the game's own directory (the overlay must never write there, and must not
/// take the game folder's names over).
fn save_root(ruby: &Ruby, create: bool) -> Option<PathBuf> {
    let table = crate::engine_module::engine(ruby).ok()?;
    // SAFETY: the table's `data_directory` answers an owned NUL-terminated
    // string, freed with the table's own `free_string`.
    let text = unsafe { (table.data_directory)() };
    let bytes = unsafe { host::c_text(text) }?;
    unsafe { (table.free_string)(text) };
    let named = name_path(&bytes)?;
    if !named.is_absolute() {
        return None;
    }
    if create && std::fs::create_dir_all(&named).is_err() {
        return None;
    }
    let root = named.canonicalize().ok()?;
    let game = std::env::current_dir().ok()?.canonicalize().ok()?;
    if root.starts_with(&game) {
        return None;
    }
    Some(root)
}

/// The save root's file for a save name, when the name itself (not a symbolic
/// link) is a regular file there. The name has one component, so the file cannot
/// be outside the root.
fn save_file(ruby: &Ruby, name: &[u8]) -> Option<PathBuf> {
    save_name(name)?;
    let root = save_root(ruby, false)?;
    let target = root.join(name_path(name)?);
    let meta = std::fs::symlink_metadata(&target).ok()?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return None;
    }
    Some(target)
}

/// Where a save of that name goes: the save root's file. A symbolic link at that
/// name is not followed, because it could point out of the save root; anything
/// else there (a folder, a broken file) is left to Ruby's own `File.open` to
/// refuse, so the write never falls back into the game's folder.
fn save_write_target(ruby: &Ruby, name: &[u8]) -> Option<PathBuf> {
    save_name(name)?;
    let root = save_root(ruby, true)?;
    let target = root.join(name_path(name)?);
    match std::fs::symlink_metadata(&target) {
        Ok(meta) if meta.file_type().is_symlink() => None,
        _ => Some(target),
    }
}

/// `File.open`'s mode as a string, when it has one (Ruby's integer flags are not
/// read back).
fn open_mode(argv: &[Value]) -> Option<Vec<u8>> {
    let mode = RString::from_value(*argv.get(1)?)?;
    // SAFETY: the string is alive for the call, which copies its bytes.
    Some(unsafe { mode.as_slice() }.to_vec())
}

/// Whether a `File.open`-family call creates, truncates or appends the file. A
/// missing mode is `"r"`. Integer flags count as a write: a save must not be
/// sent into the game's folder, and the flags are not read back.
fn opens_for_write(argv: &[Value]) -> bool {
    if argv.len() < 2 {
        return false;
    }
    match open_mode(argv) {
        None => true,
        Some(mode) => match mode.first() {
            Some(b'w' | b'a') => true,
            Some(b'r') => mode.contains(&b'+'),
            _ => true,
        },
    }
}

/// Whether a `File.open`-family call updates a file in place (`"r+"`), which
/// needs the save an earlier version left in the game's folder copied into the
/// save root first.
fn opens_for_update(argv: &[Value]) -> bool {
    open_mode(argv).is_some_and(|mode| mode.first() == Some(&b'r') && mode.contains(&b'+'))
}

/// Copies a legacy save of that name from the game's folder into the save root,
/// for an update-in-place open. The game's folder is only read; the original is
/// left where it is.
fn seed_legacy(ruby: &Ruby, name: &[u8]) {
    let Some(root) = save_root(ruby, true) else {
        return;
    };
    let Some(relative) = name_path(name) else {
        return;
    };
    let target = root.join(&relative);
    if std::fs::symlink_metadata(&target).is_ok() {
        return;
    }
    let Ok(game) = std::env::current_dir() else {
        return;
    };
    let legacy = game.join(&relative);
    if std::fs::metadata(&legacy).is_ok_and(|meta| meta.is_file()) {
        let _ = std::fs::copy(&legacy, &target);
    }
}

/// The save root's path a `File.open`/`File.new` of this call should use. A read
/// of a save the root does not have keeps Ruby's own name, so a save from an
/// earlier version (in the game's folder) still opens.
fn mapped_open(ruby: &Ruby, argv: &[Value]) -> Option<PathBuf> {
    let name = RString::from_value(*argv.first()?)?;
    // SAFETY: the string is alive for the call, which does not keep the slice.
    let name = unsafe { name.as_slice() };
    save_name(name)?;
    if opens_for_update(argv) {
        seed_legacy(ruby, name);
    }
    if opens_for_write(argv) {
        save_write_target(ruby, name)
    } else {
        save_file(ruby, name)
    }
}

/// The save root's file for a one-argument `File`/`FileTest` question.
fn save_argument(ruby: &Ruby, path: Value) -> Option<PathBuf> {
    let name = RString::from_value(path)?;
    // SAFETY: the string is alive for the call, which does not keep the slice.
    save_file(ruby, unsafe { name.as_slice() })
}

/// The block of the current method call, when the caller gave one.
fn current_block() -> Option<Proc> {
    // SAFETY: the calls only read the current frame's block; the block proc is
    // owned by Ruby like any other value.
    unsafe {
        if rb_sys::rb_block_given_p() == 0 {
            return None;
        }
        Proc::from_value(Value::from_raw(rb_sys::rb_block_proc()))
    }
}

/// The id of one of the aliases, interned.
fn alias_id(method: &str) -> rb_sys::ID {
    // SAFETY: the name is a Rust string; `rb_intern2` reads its bytes only.
    unsafe { rb_sys::rb_intern2(method.as_ptr().cast(), method.len() as _) }
}

/// Calls the original method `method` on `receiver` with the arguments and the
/// block as they came, keyword hash included, so that argument errors,
/// coercions and every other Ruby answer stay Ruby's.
fn forward(
    _ruby: &Ruby,
    receiver: Value,
    method: &str,
    argv: &[Value],
    block: Option<Proc>,
) -> Result<Value, Error> {
    let id = alias_id(method);
    // SAFETY: the keyword flag and the arguments belong to this call's frame;
    // the callee gets the same arguments the overridden method would have.
    let keywords = c_int::from(unsafe { rb_sys::rb_keyword_given_p() } != 0);
    let argc = argv.len() as c_int;
    // `magnus::Value` is Ruby's `VALUE`; the C calls want the raw pointer.
    let args = argv.as_ptr().cast();
    binding::protect_raw(|| unsafe {
        match block {
            Some(block) => rb_sys::rb_funcall_with_block_kw(
                receiver.as_raw(),
                id,
                argc,
                args,
                block.as_raw(),
                keywords,
            ),
            None => rb_sys::rb_funcallv_kw(receiver.as_raw(), id, argc, args, keywords),
        }
    })
}

/// [`forward`] with the save root's path as the first argument, when the overlay
/// has one for the call.
fn forward_path(
    ruby: &Ruby,
    receiver: Value,
    method: &str,
    argv: &[Value],
    path: Option<PathBuf>,
) -> Result<Value, Error> {
    let Some(path) = path else {
        return forward(ruby, receiver, method, argv, current_block());
    };
    let mapped = path_value(ruby, &path);
    // The other arguments are the caller's own (and reachable from its frame);
    // `mapped` is a local, which Ruby's conservative stack scan roots.
    let mut args = argv.to_vec();
    args[0] = mapped.as_value();
    forward(ruby, receiver, method, &args, current_block())
}

/// Whether a `Dir.glob` pattern names save files at all: only those are merged.
fn save_pattern(pattern: &[u8]) -> bool {
    if pattern.contains(&0) || pattern.contains(&b'/') || pattern.contains(&b'\\') {
        return false;
    }
    SAVE_EXTENSIONS
        .iter()
        .any(|extension| pattern.ends_with(extension))
}

/// A keyword of a `Dir.glob` call, when the call passed any.
fn glob_option(ruby: &Ruby, argv: &[Value], name: &str) -> Option<Value> {
    let options = RHash::from_value(*argv.last()?)?;
    options.get(ruby.to_symbol(name))
}

fn is_false(value: Value) -> bool {
    value.as_raw() == rb_sys::special_consts::Qfalse as VALUE
}

fn is_nil(value: Value) -> bool {
    value.as_raw() == rb_sys::special_consts::Qnil as VALUE
}

/// The bytes of an entry name.
fn os_bytes(name: &std::ffi::OsStr) -> Vec<u8> {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        name.as_bytes().to_vec()
    }
    #[cfg(not(unix))]
    {
        name.to_string_lossy().into_owned().into_bytes()
    }
}

/// The save root's entries a `Dir.glob` call should also list. Only the simple
/// stock shape is taken on: one String pattern with a save extension and no
/// separator, no `base:`. Anything else is Ruby's alone, so a glob of the game's
/// own folder is never widened with the engine's files (the data directory also
/// holds `mkxp.json`).
fn glob_additions(ruby: &Ruby, argv: &[Value]) -> Vec<Vec<u8>> {
    let Some(pattern_value) = argv.first().and_then(|value| RString::from_value(*value)) else {
        return Vec::new();
    };
    // SAFETY: the strings are alive for the call, which copies what it keeps.
    let pattern = unsafe { pattern_value.as_slice() };
    if !save_pattern(pattern) {
        return Vec::new();
    }
    if matches!(glob_option(ruby, argv, "base"), Some(base) if !is_nil(base)) {
        return Vec::new();
    }
    let Some(root) = save_root(ruby, false) else {
        return Vec::new();
    };
    let flags = argv
        .get(1)
        .and_then(|flags| i64::try_convert(*flags).ok())
        .unwrap_or(0);
    let Ok(entries) = std::fs::read_dir(&root) else {
        return Vec::new();
    };
    let mut names = Vec::new();
    for entry in entries.flatten() {
        let name = os_bytes(&entry.file_name());
        if !save_pattern(&name) {
            continue;
        }
        // A symbolic link is not followed, as in `save_file`.
        if !entry.file_type().is_ok_and(|kind| kind.is_file()) {
            continue;
        }
        let matched: bool = ruby
            .class_file()
            .funcall(
                "fnmatch?",
                (pattern_value, ruby.str_from_slice(&name), flags),
            )
            .unwrap_or(false);
        if matched {
            names.push(name);
        }
    }
    names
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
    // A save name writes into the save root; anything else is File.open's own
    // business.
    // SAFETY: the string is alive for the call, which does not keep the slice.
    let target = save_write_target(ruby, unsafe { name.as_slice() });
    let file_name = match target {
        Some(path) => path_value(ruby, &path).as_value(),
        None => name.as_value(),
    };
    // rb_file_open_str(name, "wb"): File.open(name, "wb").
    let file: Value = ruby
        .class_file()
        .funcall("open", (file_name, ruby.str_new("wb")))?;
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

// --- the overridden methods ----------------------------------------------------

/// `File.open`: a save name opens the save root's file, for reading (when the
/// root has it) and for writing. The block and every other argument are the
/// caller's.
fn file_open(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    forward_path(ruby, this, ALIAS_OPEN, argv, mapped_open(ruby, argv))
}

/// `File.new`, as `File.open` without a block.
fn file_new(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    forward_path(ruby, this, ALIAS_NEW, argv, mapped_open(ruby, argv))
}

/// `File.exist?`/`FileTest.exist?`: a save the save root holds is there, even
/// though the game's folder has no such file.
fn file_exist(ruby: &Ruby, this: Value, path: Value) -> Result<Value, Error> {
    if save_argument(ruby, path).is_some() {
        return Ok(ruby.qtrue().as_value());
    }
    forward(ruby, this, ALIAS_EXIST, &[path], None)
}

/// `File.file?`/`FileTest.file?`: the save root's file is a file.
fn file_file(ruby: &Ruby, this: Value, path: Value) -> Result<Value, Error> {
    if save_argument(ruby, path).is_some() {
        return Ok(ruby.qtrue().as_value());
    }
    forward(ruby, this, ALIAS_FILE, &[path], None)
}

/// `File.mtime`: the save root's file's time.
fn file_mtime(ruby: &Ruby, this: Value, path: Value) -> Result<Value, Error> {
    let mapped = save_argument(ruby, path);
    forward_path(ruby, this, ALIAS_MTIME, &[path], mapped)
}

/// `File.delete`: a save the save root holds is deleted from there, never from
/// the game's folder. The rest of the arguments are the caller's (Ruby's
/// `File.delete` takes any number of names; only the first is a save name).
fn file_delete(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    let mapped = argv
        .first()
        .copied()
        .and_then(|path| save_argument(ruby, path));
    forward_path(ruby, this, ALIAS_DELETE, argv, mapped)
}

/// `File.binread`, which is how `Kernel.load_data` reads a save from the save
/// root.
fn file_binread(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    let mapped = argv
        .first()
        .copied()
        .and_then(|path| save_argument(ruby, path));
    forward_path(ruby, this, ALIAS_BINREAD, argv, mapped)
}

/// `Dir.glob`: a save-file pattern also lists the save root's files, so the
/// stock title screen's `Dir.glob('Save*.rxdata')` (the "Continue" check) sees
/// the saves. The original is asked first, without the block, so its argument
/// rules and its matches are Ruby's.
fn dir_glob(ruby: &Ruby, this: Value, args: RArray) -> Result<Value, Error> {
    // SAFETY: the array is the call's own argument list and is not kept.
    let argv = unsafe { args.as_slice() };
    let block = current_block();
    let listed = RArray::try_convert(forward(ruby, this, ALIAS_GLOB, argv, None)?)?;
    let additions = glob_additions(ruby, argv);
    if additions.is_empty() {
        return match block {
            Some(block) => yield_names(ruby, block, listed),
            None => Ok(listed.as_value()),
        };
    }
    let mut seen: Vec<Vec<u8>> = Vec::with_capacity(listed.len() + additions.len());
    let merged = ruby.ary_new_capa(listed.len() + additions.len());
    for name in listed {
        if let Some(text) = RString::from_value(name) {
            // SAFETY: the string is alive while the array holds it.
            seen.push(unsafe { text.as_slice() }.to_vec());
        }
        merged.push(name)?;
    }
    for name in additions {
        if seen.contains(&name) {
            continue;
        }
        seen.push(name.clone());
        merged.push(ruby.str_from_slice(&name))?;
    }
    // `Dir.glob` sorts its answer unless `sort: false`; the merged list is
    // sorted the same way only when the root added something.
    let sorted = !matches!(glob_option(ruby, argv, "sort"), Some(sort) if is_false(sort));
    if sorted {
        let _: Value = merged.funcall("sort!", ())?;
    }
    match block {
        Some(block) => yield_names(ruby, block, merged),
        None => Ok(merged.as_value()),
    }
}

/// Yields each name to `Dir.glob`'s block and answers `nil`, as Ruby does.
fn yield_names(ruby: &Ruby, block: Proc, names: RArray) -> Result<Value, Error> {
    for name in names {
        let _: Value = block.call((name,))?;
    }
    Ok(ruby.qnil().as_value())
}

/// Defines `name` on `$class`'s singleton class, keeping Ruby's own method under
/// `$alias`. A second `define` leaves the first pair in place, so a wrapper can
/// never end up calling itself.
macro_rules! keep_original {
    ($class:expr, $alias:expr, $name:expr, $wrapper:expr) => {{
        let class: RClass = $class;
        if !class.funcall::<_, _, bool>("method_defined?", ($alias,))? {
            class.define_alias($alias, $name)?;
            class.define_method($name, $wrapper)?;
        }
    }};
}

/// Defines the save overlay: the stock RGSS save screens' `File` and `Dir`
/// methods ([`save_name`]) and `Kernel.load_data`/`save_data`.
fn define_saves(ruby: &Ruby) -> Result<(), Error> {
    let file = ruby.class_file().singleton_class()?;
    keep_original!(file, ALIAS_OPEN, "open", method!(file_open, -1));
    keep_original!(file, ALIAS_NEW, "new", method!(file_new, -1));
    keep_original!(file, ALIAS_EXIST, "exist?", method!(file_exist, 1));
    keep_original!(file, ALIAS_FILE, "file?", method!(file_file, 1));
    keep_original!(file, ALIAS_MTIME, "mtime", method!(file_mtime, 1));
    keep_original!(file, ALIAS_DELETE, "delete", method!(file_delete, -1));
    keep_original!(file, ALIAS_BINREAD, "binread", method!(file_binread, -1));

    let tests: RModule = ruby.class_object().const_get("FileTest")?;
    let tests = tests.singleton_class()?;
    keep_original!(tests, ALIAS_EXIST, "exist?", method!(file_exist, 1));
    keep_original!(tests, ALIAS_FILE, "file?", method!(file_file, 1));

    let dir = ruby.class_dir().singleton_class()?;
    keep_original!(dir, ALIAS_GLOB, "glob", method!(dir_glob, -2));
    Ok(())
}

/// Defines `FileInt` (a subclass of `IO`), `Kernel.load_data`/`save_data`, the
/// `Marshal.load` wrapper and the save overlay, in the C++'s order.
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

    // The alias is what the wrapper calls, so it is made once: defining it
    // again after a second `define` would point it at the wrapper itself.
    let marshal: RModule = ruby.class_object().const_get("Marshal")?;
    let singleton = marshal.singleton_class()?;
    if !singleton.funcall::<_, _, bool>("method_defined?", ("_mkxp_load_alias",))? {
        singleton.define_alias("_mkxp_load_alias", "load")?;
        marshal.define_module_function("load", function!(marshal_load, -1))?;
    }

    define_saves(ruby)?;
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

    #[test]
    fn a_save_name_is_one_bare_rpg_maker_name() {
        for name in [
            &b"Save1.rxdata"[..],
            b"Save01.rvdata",
            b"Save9.rvdata2",
            b"Game.rxdata",
            b"File A.rxdata",
        ] {
            assert_eq!(save_name(name), Some(name));
        }
        // Not a save name: a path, a traversal, another extension, a case
        // variant, a bare extension, or a NUL (Ruby's own path rules answer
        // those).
        for name in [
            &b""[..],
            b".",
            b"..",
            b"Save1.rxdata/x",
            b"Save1.rxdata\\x",
            b"../Save1.rxdata",
            b"/Save1.rxdata",
            b"save1.txt",
            b"Save1.RXDATA",
            b".rxdata",
            b"Save1.rxdata\0x",
        ] {
            assert_eq!(save_name(name), None, "{:?}", String::from_utf8_lossy(name));
        }
    }

    #[test]
    fn a_save_pattern_names_save_files_only() {
        assert!(save_pattern(b"Save*.rxdata"));
        assert!(save_pattern(b"*.rvdata"));
        assert!(save_pattern(b"*.rvdata2"));
        // A glob without a save extension, one with a folder, or a name that
        // only looks like one keeps Ruby's answer alone.
        assert!(!save_pattern(b"*"));
        assert!(!save_pattern(b"Save*.rxdata2"));
        assert!(!save_pattern(b"Data/Save*.rxdata"));
        assert!(!save_pattern(b"Save1.rxdata\\x"));
    }
}
