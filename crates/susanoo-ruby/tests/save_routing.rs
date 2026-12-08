//! The save overlay in a real VM: `Kernel.save_data`/`load_data` and Ruby's own
//! `File`/`FileTest`/`Dir` methods pointed at the game's app-owned save
//! directory, against a real temporary game folder and save root.
//!
//! One VM per process, so this file is its own test binary. The host's tables
//! are stubs: the engine's VFS keeps its files in memory (the packaged game
//! data and a save an earlier version left in the game folder), and the engine
//! module table answers `System.data_directory` with the save root this test
//! makes. What is checked is what a stock RGSS save screen and the RGSS save API
//! can observe: where a save lands, where it is read back from, what the
//! existence/time questions answer, which names `Dir.glob` lists, and that
//! packaged data, legacy saves and the old argument messages are unchanged.
//! `docs/saves.md` is the referee.

use std::collections::BTreeMap;
use std::ffi::{CStr, CString, c_char, c_double, c_int, c_void};
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::UNIX_EPOCH;

use susanoo_ruby::engine_module::EngineRubyModule;
use susanoo_ruby::host::{self, EngineRubyHost, HostHttp, HostJson, HostVfs};

/// The host's packaged files (the game folder and its archives), by name.
static FILES: Mutex<BTreeMap<String, Vec<u8>>> = Mutex::new(BTreeMap::new());

/// What `System.data_directory` answers; `None` → an empty string.
static DATA_DIRECTORY: Mutex<Option<String>> = Mutex::new(None);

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

// --- the engine module table's stub --------------------------------------------

/// An owned C string for the table's `char *` results, freed by `free_string`.
fn owned(text: &str) -> *mut c_char {
    CString::new(text).expect("no NUL").into_raw()
}

unsafe fn text(value: *const c_char) -> String {
    if value.is_null() {
        String::new()
    } else {
        unsafe { CStr::from_ptr(value) }
            .to_string_lossy()
            .into_owned()
    }
}

unsafe extern "C" fn free_string(value: *mut c_char) {
    if !value.is_null() {
        drop(unsafe { CString::from_raw(value) });
    }
}

unsafe extern "C" fn rgss_version() -> c_int {
    1
}
unsafe extern "C" fn run_time() -> c_double {
    0.0
}
unsafe extern "C" fn version() -> *const c_char {
    c"test".as_ptr()
}
unsafe extern "C" fn platform() -> c_int {
    2
}
unsafe extern "C" fn is_rosetta() -> c_int {
    0
}
unsafe extern "C" fn is_wine() -> c_int {
    0
}
unsafe extern "C" fn real_host_type() -> c_int {
    1
}
unsafe extern "C" fn system_language() -> *mut c_char {
    owned("en_US")
}
unsafe extern "C" fn user_name() -> *mut c_char {
    owned("tester")
}
unsafe extern "C" fn cpu_count() -> c_int {
    1
}
unsafe extern "C" fn system_ram() -> c_int {
    1
}
unsafe extern "C" fn power(discharging: *mut c_int, percent: *mut c_int, seconds: *mut c_int) {
    unsafe {
        *discharging = 0;
        *percent = 100;
        *seconds = -1;
    }
}
unsafe extern "C" fn game_title() -> *mut c_char {
    owned("Save Routing")
}
unsafe extern "C" fn window_title() -> *mut c_char {
    owned("Save Routing")
}
unsafe extern "C" fn user_conf_path() -> *mut c_char {
    owned("")
}
unsafe extern "C" fn editor_flags(debug: *mut c_int, battle_test: *mut c_int) {
    unsafe {
        *debug = 0;
        *battle_test = 0;
    }
}
unsafe extern "C" fn raw_settings() -> u64 {
    0
}
unsafe extern "C" fn raw_setting(_name: *const c_char) -> u64 {
    0
}
/// `System.data_directory`: what the test asked for, as an owned C string.
unsafe extern "C" fn data_directory() -> *mut c_char {
    owned(&DATA_DIRECTORY.lock().unwrap().clone().unwrap_or_default())
}
unsafe extern "C" fn file_exists(_name: *const c_char) -> c_int {
    0
}
unsafe extern "C" fn desensitize(name: *const c_char) -> *mut c_char {
    owned(&unsafe { text(name) })
}
unsafe extern "C" fn mount(
    _path: *const c_char,
    _point: *const c_char,
    _reload: c_int,
    _failure: *mut susanoo_ruby::engine_module::RubyFailure,
) {
}
unsafe extern "C" fn unmount(
    _path: *const c_char,
    _reload: c_int,
    _failure: *mut susanoo_ruby::engine_module::RubyFailure,
) {
}
unsafe extern "C" fn reload_path_cache() {}
unsafe extern "C" fn set_default_font_family(_family: *const c_char) {}
unsafe extern "C" fn request_window_rename(_title: *const c_char) {}
unsafe extern "C" fn request_settings_menu() {}
unsafe extern "C" fn show_message_box(_body: *const c_char) {}
unsafe extern "C" fn check_shutdown(_failure: *mut susanoo_ruby::engine_module::RubyFailure) {}
unsafe extern "C" fn check_reset(_failure: *mut susanoo_ruby::engine_module::RubyFailure) {}
unsafe extern "C" fn graphics_update(_failure: *mut susanoo_ruby::engine_module::RubyFailure) {}
unsafe extern "C" fn run_postload_scripts() {}
unsafe extern "C" fn rpg_module(length: *mut usize) -> *const c_char {
    unsafe { *length = 0 };
    std::ptr::null()
}
unsafe extern "C" fn debug(_body: *const c_char) {}
unsafe extern "C" fn no_csv() -> *const c_void {
    std::ptr::null()
}
unsafe extern "C" fn no_encoding() -> *const c_void {
    std::ptr::null()
}
unsafe extern "C" fn no_json() -> *const c_void {
    std::ptr::null()
}
unsafe extern "C" fn launch(_command: *const c_char) -> c_int {
    0
}

static ENGINE_MODULE: EngineRubyModule = EngineRubyModule {
    rgss_version,
    run_time,
    version,
    platform,
    is_rosetta,
    is_wine,
    real_host_type,
    system_language,
    user_name,
    cpu_count,
    system_ram,
    power,
    game_title,
    window_title,
    user_conf_path,
    editor_flags,
    raw_settings,
    raw_setting,
    data_directory,
    file_exists,
    desensitize,
    mount,
    unmount,
    reload_path_cache,
    set_default_font_family,
    request_window_rename,
    request_settings_menu,
    show_message_box,
    check_shutdown,
    check_reset,
    graphics_update,
    run_postload_scripts,
    rpg_module,
    debug,
    csv: no_csv,
    encoding: no_encoding,
    json: no_json,
    free_string,
    launch,
};

// --- helpers -------------------------------------------------------------------

/// Evaluates `code` and answers `"Class: message"` for the exception it raises,
/// or the value it gives as text when it raises none.
fn attempt(ruby: &magnus::Ruby, code: &str) -> String {
    let wrapped =
        format!("begin\n{code}\nrescue Exception => e\n\"#{{e.class}}: #{{e.message}}\"\nend");
    ruby.eval::<String>(&wrapped)
        .expect("the check itself must not fail")
}

/// Evaluates `code` as a boolean.
fn truth(ruby: &magnus::Ruby, code: &str) -> bool {
    ruby.eval(code).expect("eval")
}

fn set_data_directory(root: Option<&PathBuf>) {
    *DATA_DIRECTORY.lock().unwrap() = root.map(|path| path.to_string_lossy().into_owned());
}

/// The Marshal bytes of a small Ruby value, for the host's in-memory files.
fn dumped(ruby: &magnus::Ruby, code: &str) -> Vec<u8> {
    let bytes: magnus::RString = ruby
        .eval(&format!("Marshal.dump({code})"))
        .expect("marshal");
    // SAFETY: the string is alive for the copy.
    unsafe { bytes.as_slice() }.to_vec()
}

#[test]
fn saves_go_to_the_save_root_and_older_ones_still_load() {
    // SAFETY: the only Ruby VM in this test process, started on this thread and
    // kept until the process ends.
    let cleanup = unsafe { magnus::embed::init() };
    let ruby = &*cleanup;

    let base = std::env::temp_dir().join(format!("susanoo-save-routing-{}", std::process::id()));
    let game = base.join("game");
    let root = base.join("data/saves/Game-12345678");
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&game).expect("the game folder");
    std::fs::create_dir_all(&root).expect("the save root");
    let original = std::env::current_dir().expect("a working directory");
    std::env::set_current_dir(&game).expect("the game folder as working directory");

    set_data_directory(Some(&root));
    host::install(&ENGINE_HOST);
    susanoo_ruby::engine_module::install(&ENGINE_MODULE);
    susanoo_ruby::filesystem::define(ruby).expect("define");

    // The shapes are the Ruby ones, except `Dir.glob`, which Ruby defines with
    // arity -2 and `rb_define_method_id` (what every Rust-defined method here
    // goes through) registers as -1. Calls behave the same: the arguments are
    // forwarded to Ruby's own `glob`, whose messages answer.
    let shapes: String = ruby
        .eval(
            "[File.method(:open).arity, File.method(:exist?).arity, \
              FileTest.method(:exist?).arity, File.method(:mtime).arity, \
              Dir.method(:glob).arity].join(\",\")",
        )
        .expect("shape");
    assert_eq!(shapes, "-1,1,1,1,-1");
    assert_eq!(
        attempt(ruby, "Dir.glob()"),
        "ArgumentError: wrong number of arguments (given 0, expected 1..2)"
    );

    // `Kernel.save_data` writes into the save root, never the game's folder.
    ruby.eval::<magnus::Value>("Kernel.save_data([1, 2], \"Save1.rxdata\")")
        .expect("save_data");
    assert!(
        root.join("Save1.rxdata").is_file(),
        "the save is in the root"
    );
    assert!(
        !game.join("Save1.rxdata").exists(),
        "nothing is written into the game folder"
    );
    assert!(truth(ruby, "Kernel.load_data(\"Save1.rxdata\") == [1, 2]"));

    // The stock save screen's own way: `File.open` plus `Marshal.dump`.
    ruby.eval::<magnus::Value>(
        "File.open(\"Save2.rxdata\", \"wb\") { |file| Marshal.dump({score: 7}, file) }",
    )
    .expect("File.open write");
    assert!(root.join("Save2.rxdata").is_file());
    assert!(!game.join("Save2.rxdata").exists());
    assert_eq!(
        attempt(
            ruby,
            "File.open(\"Save2.rxdata\", \"rb\") { |file| Marshal.load(file)[:score] }.to_s"
        ),
        "7"
    );
    // A block is the caller's own, `break` and `return` included.
    assert_eq!(
        attempt(
            ruby,
            "File.open(\"Save1.rxdata\", \"rb\") { break 42 }.to_s"
        ),
        "42"
    );
    assert_eq!(
        attempt(
            ruby,
            "def surface_return; File.open(\"Save1.rxdata\", \"rb\") { return :inner }; \
             :outer; end; surface_return.inspect"
        ),
        ":inner"
    );
    // `File.new` is the same open.
    ruby.eval::<magnus::Value>(
        "io = File.new(\"Save3.rxdata\", \"wb\"); Marshal.dump([3], io); io.close",
    )
    .expect("File.new write");
    assert!(root.join("Save3.rxdata").is_file());

    // The existence, file and time questions the stock save window asks.
    assert!(truth(
        ruby,
        "[File.exist?(\"Save1.rxdata\"), FileTest.exist?(\"Save1.rxdata\"), \
          File.file?(\"Save1.rxdata\"), FileTest.file?(\"Save1.rxdata\")].all?"
    ));
    let seconds = std::fs::metadata(root.join("Save1.rxdata"))
        .expect("the save")
        .modified()
        .expect("a modification time")
        .duration_since(UNIX_EPOCH)
        .expect("a time after the epoch")
        .as_secs();
    assert_eq!(
        ruby.eval::<i64>("File.mtime(\"Save1.rxdata\").to_i")
            .expect("mtime") as u64,
        seconds
    );

    // A `Dir.glob` block is the caller's too.
    assert_eq!(
        attempt(ruby, "Dir.glob(\"Save*.rxdata\") { break :stop }.inspect"),
        ":stop"
    );

    // Deleting a save removes the save root's file, and only that.
    assert_eq!(attempt(ruby, "File.delete(\"Save3.rxdata\").to_s"), "1");
    assert!(!root.join("Save3.rxdata").exists());

    // `Dir.glob` sees the saves, and nothing else the root holds (the engine's
    // own user configuration lives there too), for a bare `*` pattern.
    std::fs::write(root.join("mkxp.json"), "{}").expect("the engine's own file");
    assert_eq!(
        attempt(ruby, "Dir.glob(\"Save*.rxdata\").inspect"),
        "[\"Save1.rxdata\", \"Save2.rxdata\"]"
    );
    assert!(truth(
        ruby,
        "Dir.glob(\"*\").none? { |name| name == \"Save1.rxdata\" } && \
         Dir.glob(\"*\").none? { |name| name == \"mkxp.json\" }"
    ));
    // The block form yields the same names and answers nil.
    assert_eq!(
        attempt(
            ruby,
            "names = []; answer = Dir.glob(\"Save*.rxdata\") { |name| names << name }; \
             [answer.inspect, names.inspect].join(\" \")"
        ),
        "nil [\"Save1.rxdata\", \"Save2.rxdata\"]"
    );
    // `sort: false` and an explicit `base:` are forwarded as keywords, and a
    // `base:` glob is Ruby's alone (the additions are relative to the working
    // directory, not to a base), so it lists the game's folder only.
    assert_eq!(
        attempt(
            ruby,
            "Dir.glob(\"Save*.rxdata\", 0, sort: false).sort.inspect"
        ),
        "[\"Save1.rxdata\", \"Save2.rxdata\"]"
    );
    assert_eq!(
        attempt(ruby, "Dir.glob(\"no-such-dir/Save*.rxdata\").size.to_s"),
        "0"
    );
    std::fs::write(root.join("Save6.rxdata"), dumped(ruby, "[6]")).expect("a save");
    assert_eq!(
        attempt(
            ruby,
            "Dir.glob(\"Save*.rxdata\", 0, base: \"%BASE%\").inspect"
        )
        .replace("%BASE%", &game.to_string_lossy()),
        "[]"
    );
    std::fs::remove_file(root.join("Save6.rxdata")).expect("the save");

    // `File.binread` and `load_data`'s `raw` form read the save's bytes.
    let saved = std::fs::read(root.join("Save1.rxdata")).expect("the save's bytes");
    assert_eq!(
        attempt(ruby, "File.binread(\"Save1.rxdata\").unpack1(\"H*\")"),
        saved
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>()
    );
    assert!(truth(
        ruby,
        "Kernel.load_data(\"Save1.rxdata\", true).encoding == Encoding::BINARY"
    ));

    // A save an earlier version left in the game's folder still loads: through
    // `File.exist?`/`File.open` (the working directory) and through the engine's
    // VFS (`load_data`), and the packaged data is untouched.
    let legacy = dumped(ruby, "[9]");
    std::fs::write(game.join("Save9.rxdata"), &legacy).expect("a legacy save");
    FILES
        .lock()
        .unwrap()
        .insert("Save9.rxdata".to_string(), legacy.clone());
    FILES
        .lock()
        .unwrap()
        .insert("Data/System.rxdata".to_string(), dumped(ruby, "[42]"));
    assert!(truth(ruby, "File.exist?(\"Save9.rxdata\")"));
    // The time question falls back to the game's folder for a save only it has.
    assert_eq!(
        ruby.eval::<i64>("File.mtime(\"Save9.rxdata\").to_i")
            .expect("legacy mtime"),
        std::fs::metadata(game.join("Save9.rxdata"))
            .expect("the legacy save")
            .modified()
            .expect("a modification time")
            .duration_since(UNIX_EPOCH)
            .expect("a time after the epoch")
            .as_secs() as i64
    );
    assert_eq!(
        attempt(
            ruby,
            "File.open(\"Save9.rxdata\", \"rb\") { |file| Marshal.load(file) }.inspect"
        ),
        "[9]"
    );
    assert!(truth(ruby, "Kernel.load_data(\"Save9.rxdata\") == [9]"));
    // The packaged data is read from the game, not from the save root, even
    // though the root has saves.
    assert!(truth(
        ruby,
        "Kernel.load_data(\"Data/System.rxdata\") == [42]"
    ));
    assert_eq!(
        attempt(ruby, "Dir.glob(\"Save*.rxdata\").inspect"),
        "[\"Save1.rxdata\", \"Save2.rxdata\", \"Save9.rxdata\"]"
    );

    // Saving that same slot now writes the save root and leaves the game's
    // folder alone: the old save is never moved or changed.
    ruby.eval::<magnus::Value>("Kernel.save_data([90], \"Save9.rxdata\")")
        .expect("save_data over a legacy save");
    assert!(root.join("Save9.rxdata").is_file());
    assert_eq!(
        std::fs::read(game.join("Save9.rxdata")).expect("the legacy save"),
        legacy
    );
    assert!(truth(ruby, "Kernel.load_data(\"Save9.rxdata\") == [90]"));

    // An update-in-place open of a save only the game's folder has copies it
    // into the save root first (`r+` needs a file there); the original stays.
    std::fs::write(game.join("Save7.rxdata"), dumped(ruby, "[7]")).expect("a legacy save");
    assert_eq!(
        attempt(
            ruby,
            "File.open(\"Save7.rxdata\", \"r+b\") { |file| file.pos }.to_s"
        ),
        "0"
    );
    assert_eq!(
        std::fs::read(root.join("Save7.rxdata")).expect("the seeded save"),
        dumped(ruby, "[7]")
    );

    // A symbolic link in the save root is not followed: a save name that is a
    // link to a file outside the root is not there, and a write of it does not
    // go through the link.
    let outside = base.join("outside.rxdata");
    std::fs::write(&outside, b"outside").expect("a file outside the save root");
    std::os::unix::fs::symlink(&outside, root.join("Save6.rxdata")).expect("a symbolic link");
    assert!(!truth(ruby, "File.exist?(\"Save6.rxdata\")"));
    ruby.eval::<magnus::Value>("Kernel.save_data([6], \"Save6.rxdata\")")
        .expect("save_data of a linked name");
    assert_eq!(
        std::fs::read(&outside).expect("the file outside"),
        b"outside",
        "the link is not written through"
    );
    std::fs::remove_file(root.join("Save6.rxdata")).expect("the symbolic link");

    // Names that are not save names are Ruby's alone, exactly as before: a
    // packaged data name is not taken over, and neither is a name with a
    // separator or a `..`.
    std::fs::create_dir_all(game.join("Data")).expect("the game's data folder");
    ruby.eval::<magnus::Value>("Kernel.save_data([5], \"Data/System.rxdata\")")
        .expect("save_data of a data name");
    assert!(game.join("Data/System.rxdata").is_file());
    assert!(!root.join("Data").exists());
    ruby.eval::<magnus::Value>("File.open(\"../Save5.rxdata\", \"wb\") { |f| f.write(\"x\") }")
        .expect("File.open outside the game");
    assert!(!root.join("Save5.rxdata").exists());
    assert!(base.join("Save5.rxdata").is_file());

    // The argument messages are Ruby's own, not the overlay's.
    assert_eq!(
        attempt(ruby, "File.exist?()"),
        "ArgumentError: wrong number of arguments (given 0, expected 1)"
    );
    assert_eq!(
        attempt(ruby, "Dir.glob(1)"),
        "TypeError: no implicit conversion of Integer into String"
    );
    assert_eq!(
        attempt(ruby, "File.open()"),
        "ArgumentError: wrong number of arguments (given 0, expected 1..3)"
    );

    // Defining the overlay again keeps the original aliases: a wrapper must
    // never end up calling itself.
    susanoo_ruby::filesystem::define(ruby).expect("define twice");
    assert!(truth(ruby, "File.exist?(\"Save1.rxdata\")"));
    assert!(truth(ruby, "Kernel.load_data(\"Save1.rxdata\") == [1, 2]"));
    assert!(truth(
        ruby,
        "File.open(\"Save2.rxdata\", \"rb\") { |file| Marshal.load(file)[:score] } == 7"
    ));

    // A data directory that is the game's own folder is refused: the overlay
    // stays out of the way and the old answer (the working directory) stands,
    // rather than a name meaning two places.
    set_data_directory(Some(&game));
    ruby.eval::<magnus::Value>("Kernel.save_data([8], \"Save8.rxdata\")")
        .expect("save_data with no usable save root");
    assert!(game.join("Save8.rxdata").is_file());
    assert!(!root.join("Save8.rxdata").exists());
    // A relative data directory is refused the same way.
    set_data_directory(Some(&PathBuf::from("relative/saves")));
    assert_eq!(
        attempt(ruby, "Kernel.save_data([4], \"Save4.rxdata\"); \"ok\""),
        "ok"
    );
    assert!(game.join("Save4.rxdata").is_file());
    assert!(!root.join("Save4.rxdata").exists());

    std::env::set_current_dir(&original).expect("the original working directory");
    std::fs::remove_dir_all(&base).expect("the temporary tree");
}
