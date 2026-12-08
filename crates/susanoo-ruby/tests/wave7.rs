//! Wave 7 in a real VM: `FileInt`, `Kernel.load_data`/`save_data` and the
//! `Marshal.load` wrapper, against an in-memory host file table.
//!
//! One VM per process, so this file is its own test binary (as `vm.rs` is).
//! The host's tables are stubs: the file table keeps its files in memory, and
//! the HTTP and JSON tables are absent (NULL). The checks are what Rust owns:
//! arity and argument messages (rb_get_args and rb_scan_args), the file
//! contents a script reads, the UTF-8 re-tagging of Marshal.load, and the
//! close-after-read.
//!
//! Not here, because they need the engine's own RGSSError class or a live
//! engine: the `disposed fileInt` error of a never-opened FileInt, and the
//! host's real file system (archives, encrypted archives, mounted folders).

use std::collections::BTreeMap;
use std::ffi::{CStr, c_char, c_int, c_void};
use std::sync::Mutex;

use susanoo_ruby::host::{self, EngineRubyHost, HostHttp, HostJson, HostVfs};

/// The in-memory files a test can open by name.
static FILES: Mutex<BTreeMap<String, Vec<u8>>> = Mutex::new(BTreeMap::new());

/// One open file: its bytes and the read position.
struct Open {
    data: Vec<u8>,
    pos: u64,
}

unsafe extern "C" fn open(path: *const c_char, error: *mut c_int) -> *mut c_void {
    let name = unsafe { CStr::from_ptr(path) }
        .to_string_lossy()
        .into_owned();
    match FILES.lock().unwrap().get(&name) {
        Some(data) => {
            if !error.is_null() {
                unsafe { *error = 0 };
            }
            Box::into_raw(Box::new(Open {
                data: data.clone(),
                pos: 0,
            })) as *mut c_void
        }
        None => {
            if !error.is_null() {
                unsafe { *error = -1 };
            }
            std::ptr::null_mut()
        }
    }
}

unsafe extern "C" fn read(file: *mut c_void, buffer: *mut u8, length: u64) -> i64 {
    let open = unsafe { &mut *(file as *mut Open) };
    let left = open.data.len().saturating_sub(open.pos as usize);
    let count = left.min(length as usize);
    unsafe {
        std::ptr::copy_nonoverlapping(open.data.as_ptr().add(open.pos as usize), buffer, count)
    };
    open.pos += count as u64;
    count as i64
}

unsafe extern "C" fn seek(file: *mut c_void, position: u64) -> c_int {
    let open = unsafe { &mut *(file as *mut Open) };
    if position as usize <= open.data.len() {
        open.pos = position;
        1
    } else {
        0
    }
}

unsafe extern "C" fn tell(file: *mut c_void) -> i64 {
    unsafe { &*(file as *mut Open) }.pos as i64
}

unsafe extern "C" fn length(file: *mut c_void) -> i64 {
    unsafe { &*(file as *mut Open) }.data.len() as i64
}

unsafe extern "C" fn close(file: *mut c_void) {
    drop(unsafe { Box::from_raw(file as *mut Open) });
}

unsafe extern "C" fn unused_reset(_allow: c_int) {}
unsafe extern "C" fn unused_mount(_p: *const c_char, _q: *const c_char) -> c_int {
    -1
}
unsafe extern "C" fn unused_unmount(_p: *const c_char) -> c_int {
    -1
}
unsafe extern "C" fn unused_search(
    _ctx: *mut c_void,
    _each: unsafe extern "C" fn(*mut c_void, *const u8, usize),
) {
}
unsafe extern "C" fn unused_stat(_p: *const c_char) -> c_int {
    0
}
unsafe extern "C" fn unused_list(
    _dir: *const c_char,
    _ctx: *mut c_void,
    _each: unsafe extern "C" fn(*mut c_void, *const u8, usize),
) -> c_int {
    -1
}

static VFS: HostVfs = HostVfs {
    reset: unused_reset,
    mount: unused_mount,
    unmount: unused_unmount,
    search_path: unused_search,
    stat: unused_stat,
    list: unused_list,
    open,
    read,
    seek,
    tell,
    length,
    close,
};

unsafe extern "C" fn vfs_table() -> *const HostVfs {
    &VFS
}
unsafe extern "C" fn http_table() -> *const HostHttp {
    std::ptr::null()
}
unsafe extern "C" fn json_table() -> *const HostJson {
    std::ptr::null()
}
unsafe extern "C" fn open_read(path: *const c_char) -> *mut c_void {
    unsafe { open(path, std::ptr::null_mut()) }
}

static ENGINE_HOST: EngineRubyHost = EngineRubyHost {
    vfs: vfs_table,
    http: http_table,
    json: json_table,
    open_read,
};

/// Evaluates `code` and returns `"Class: message"` for the exception it raises,
/// or `"ok"` when it raises none.
fn raised(ruby: &magnus::Ruby, code: &str) -> String {
    let wrapped = format!(
        "begin\n{code}\n\"ok\"\nrescue Exception => e\n\"#{{e.class}}: #{{e.message}}\"\nend"
    );
    ruby.eval::<String>(&wrapped)
        .expect("the check itself must not fail")
}

#[test]
fn the_file_classes_behave_as_the_cpp_did() {
    // SAFETY: the only Ruby VM in this test process, started on this thread
    // and kept until the process ends.
    let cleanup = unsafe { magnus::embed::init() };
    let ruby = &*cleanup;
    host::install(&ENGINE_HOST);
    susanoo_ruby::filesystem::define(ruby).expect("define");

    // FileInt is an IO subclass; its methods take any count (the C++ defines
    // them with -1), except read, which scans its own argument.
    let shape: String = ruby
        .eval(
            "[FileInt.superclass.to_s, FileInt.instance_method(:read).arity, \
             FileInt.instance_method(:getbyte).arity, FileInt.instance_method(:close).arity, \
             Kernel.method(:load_data).arity, Kernel.method(:save_data).arity].join(\",\")",
        )
        .expect("shape");
    assert_eq!(shape, "IO,-1,-1,-1,-1,-1");

    // A file of raw bytes: load_data(name, true) gives the bytes, binary.
    FILES
        .lock()
        .unwrap()
        .insert("raw.bin".to_string(), b"abc".to_vec());
    let raw_ok: bool = ruby
        .eval("Kernel.load_data(\"raw.bin\", true) == \"abc\".b")
        .expect("raw");
    assert!(raw_ok, "raw bytes are read whole");
    let raw_enc: String = ruby
        .eval("Kernel.load_data(\"raw.bin\", true).encoding.to_s")
        .expect("enc");
    assert_eq!(raw_enc, "ASCII-8BIT");

    // A marshalled file: load_data unmarshals it; the strings come back UTF-8.
    let marshalled: Vec<u8> = ruby
        .eval("Marshal.dump([1, \"a\".b])")
        .map(|s: magnus::RString| unsafe { s.as_slice() }.to_vec())
        .expect("dump");
    FILES
        .lock()
        .unwrap()
        .insert("m.rvdata".to_string(), marshalled);
    let loaded: bool = ruby
        .eval("v = Kernel.load_data(\"m.rvdata\"); v == [1, \"a\"] && v[1].encoding.to_s == \"UTF-8\"")
        .expect("marshal load");
    assert!(loaded, "Marshal data loads, with UTF-8 strings");

    // Marshal.load alone: a binary string read back is re-tagged as UTF-8.
    let retagged: String = ruby
        .eval("Marshal.load(Marshal.dump(\"a\".b)).encoding.to_s")
        .expect("retag");
    assert_eq!(retagged, "UTF-8");

    // A missing file raises Errno::ENOENT with the name.
    assert_eq!(
        raised(ruby, "Kernel.load_data(\"missing.rvdata\")"),
        "Errno::ENOENT: No such file or directory - missing.rvdata"
    );

    // The count and type messages: load_data uses rb_scan_args (a range), the
    // others rb_get_args (no range).
    assert_eq!(
        raised(ruby, "Kernel.load_data"),
        "ArgumentError: wrong number of arguments (given 0, expected 1..2)"
    );
    assert_eq!(
        raised(ruby, "Kernel.load_data(1)"),
        "TypeError: no implicit conversion of Integer into String"
    );
    assert_eq!(
        raised(ruby, "Kernel.load_data(\"raw.bin\", 1)"),
        "TypeError: Argument 0: Expected bool"
    );
    assert_eq!(
        raised(ruby, "Kernel.save_data(1)"),
        "ArgumentError: wrong number of arguments"
    );
    assert_eq!(
        raised(ruby, "Kernel.save_data(1, 2)"),
        "TypeError: Argument 1: Expected string"
    );
    assert_eq!(
        raised(ruby, "Marshal.load"),
        "ArgumentError: wrong number of arguments"
    );
    // A second argument is accepted and ignored (`EXTRA_ARGUMENTS_ACCEPTED`, the
    // release build's rule): the data "x" is then Ruby's own refusal.
    assert_eq!(
        raised(ruby, "Marshal.load(\"x\", 1)"),
        "ArgumentError: marshal data too short"
    );

    // save_data writes with File.open(name, "wb") and Marshal.dump, then closes:
    // the bytes on disk are a Marshal form of the object.
    let path = std::env::temp_dir().join(format!("susanoo-wave7-{}.rvdata", std::process::id()));
    let path_text = path.to_string_lossy().replace('\\', "/");
    ruby.eval::<magnus::Value>(&format!("Kernel.save_data([1, 2], \"{path_text}\")"))
        .expect("save");
    let saved: bool = ruby
        .eval(&format!(
            "File.binread(\"{path_text}\") == Marshal.dump([1, 2]).b"
        ))
        .expect("read back");
    assert!(saved, "save_data writes Marshal.dump of the object");
    let _ = std::fs::remove_file(&path);

    the_miniffi_class_behaves_as_the_cpp_did(ruby);
}

/// `Win32API` (`MiniFFI`) in the same VM: the class, its two method names, the
/// call through `dlopen`/`dlsym`, the two arity messages and the two loader
/// messages. `libc.so.6` is the library the surface dump uses; a libc that
/// cannot be opened by that name is the only thing that makes this skip.
fn the_miniffi_class_behaves_as_the_cpp_did(ruby: &magnus::Ruby) {
    susanoo_ruby::miniffi::define(ruby).expect("define miniffi");

    // MiniFFI is the class, Win32API the same object (the C++ defined both).
    let shape: String = ruby
        .eval(
            "[MiniFFI.superclass.to_s, Win32API.equal?(MiniFFI), \
             MiniFFI.instance_method(:call).arity, MiniFFI.instance_method(:Call).arity].join(\",\")",
        )
        .expect("shape");
    assert_eq!(shape, "Object,true,-1,-1");

    // A pointer in, a number out: strlen("abcdef") is 6, also when the import
    // list is an array.
    let called: String = ruby
        .eval(
            "[[\"libc.so.6\", \"strlen\", \"p\", \"i\"], [\"libc.so.6\", \"strlen\", [\"p\"], \"l\"]]\
             .map { |a| Win32API.new(*a).call(\"abcdef\") }.join(\",\")",
        )
        .expect("call");
    assert_eq!(called, "6,6");

    // One word is passed per import, in order: the second argument of strcmp.
    let compared: i64 = ruby
        .eval("Win32API.new(\"libc.so.6\", \"strcmp\", \"pp\", \"i\").call(\"a\", \"a\")")
        .expect("strcmp");
    assert_eq!(compared, 0);

    // An unknown import letter is skipped, as the C++ skipped it: one
    // parameter, not two.
    let skipped: i64 = ruby
        .eval("Win32API.new(\"libc.so.6\", \"strlen\", \"sp\", \"l\").call(\"abc\")")
        .expect("unknown import letter");
    assert_eq!(skipped, 3);

    // Arity, then the call's own count check.
    assert_eq!(
        raised(ruby, "Win32API.new"),
        "ArgumentError: wrong number of arguments (given 0, expected 2..4)"
    );
    assert_eq!(
        raised(ruby, "Win32API.new(\"libc.so.6\")"),
        "ArgumentError: wrong number of arguments (given 1, expected 2..4)"
    );
    assert_eq!(
        raised(
            ruby,
            "Win32API.new(\"libc.so.6\", \"strlen\", \"p\", \"i\").call"
        ),
        "RuntimeError: wrong number of parameters: expected 1, got 0"
    );

    // The loader's own message, for a missing symbol and for a missing library.
    let symbol: String = ruby
        .eval(
            "begin\nWin32API.new(\"libc.so.6\", \"no_such_symbol_xyz\", \"p\", \"i\")\n\
             rescue Exception => e\n\"#{e.class}: #{e.message}\"\nend",
        )
        .expect("missing symbol");
    assert!(
        symbol.starts_with("RuntimeError: ")
            && symbol.ends_with("undefined symbol: no_such_symbol_xyz"),
        "missing symbol: {symbol}"
    );
    let library: String = ruby
        .eval(
            "begin\nWin32API.new(\"/no-such-dir/libnope.so.1\", \"f\")\n\
             rescue Exception => e\n\"#{e.class}: #{e.message}\"\nend",
        )
        .expect("missing library");
    assert!(
        library.starts_with("RuntimeError: ") && library.contains("cannot open shared object file"),
        "missing library: {library}"
    );

    // The library and the function are resolved before the import and export
    // letters are looked at, as the C++ did: a bad imports argument does not
    // hide the loader's message.
    let order: String = ruby
        .eval(
            "begin\nWin32API.new(\"/no-such-dir/libnope.so.1\", \"f\", 5)\n\
             rescue Exception => e\n\"#{e.class}: #{e.message}\"\nend",
        )
        .expect("order");
    assert!(order.contains("cannot open shared object file"), "{order}");
    assert_eq!(
        raised(ruby, "Win32API.new(\"libc.so.6\", \"strlen\", 5)"),
        "TypeError: no implicit conversion of Integer into String"
    );

    // `new` yields the object when a block is given; `new` itself returns the
    // object, as it does without a block (the C++ returned Qnil here too).
    let yielded: String = ruby
        .eval(
            "seen = nil\n\
             returned = Win32API.new(\"libc.so.6\", \"strlen\", \"p\", \"i\") { |api| seen = api.call(\"ab\") }\n\
             [seen, returned.class.to_s].join(\",\")",
        )
        .expect("block");
    assert_eq!(yielded, "2,MiniFFI");

    // An unknown export letter is void: the call gives 0, as the module docs say.
    let unknown_export: i64 = ruby
        .eval("Win32API.new(\"libc.so.6\", \"strlen\", \"p\", \"d\").call(\"abc\")")
        .expect("unknown export");
    assert_eq!(unknown_export, 0);
}
