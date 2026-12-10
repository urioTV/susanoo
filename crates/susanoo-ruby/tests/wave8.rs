//! The engine's own modules in a real VM: `System`, `CFG`, the `Kernel` methods
//! the engine adds, `String#to_utf8` and the globals — the Ruby half of
//! `binding-mri.cpp`, now `crates/susanoo-ruby/src/engine_module.rs`.
//!
//! The engine is not here, so both tables are stubs: the class table of wave 1
//! (its `exception` hands back the classes made below) and this wave's table
//! (`EngineRubyModule`), which records what it was asked to do. What is checked
//! is what the surface dump cannot see (the dump pins `System`/`CFG`/`String`
//! and the method lists): what `print`, `p`, `msgbox` and `System.puts`
//! actually write, what `System.show_settings` and `System.window_title=` ask
//! the engine for, how `rgss_main` loops on a reset and how `rgss_stop` stops,
//! and the argument rules of every method.
//!
//! One VM per process, so every check runs from this one test.

use std::ffi::{CStr, CString, c_char, c_double, c_int, c_void};
use std::ptr;
use std::sync::Mutex;
use std::sync::atomic::{AtomicI32, Ordering};

use susanoo_ruby::engine::EngineRuby;
use susanoo_ruby::engine_module::EngineRubyModule;

// --- what the stub saw ---------------------------------------------------------

#[derive(Default)]
struct Seen {
    debug: Vec<String>,
    message_boxes: Vec<String>,
    window_titles: Vec<String>,
    settings_menu: usize,
    graphics_updates: usize,
    font_families: Vec<String>,
    mounts: Vec<(String, Option<String>, i32)>,
    unmounts: Vec<(String, i32)>,
    postload_runs: usize,
    launched: Vec<String>,
}

static SEEN: Mutex<Seen> = Mutex::new(Seen {
    debug: Vec::new(),
    message_boxes: Vec::new(),
    window_titles: Vec::new(),
    settings_menu: 0,
    graphics_updates: 0,
    font_families: Vec::new(),
    mounts: Vec::new(),
    unmounts: Vec::new(),
    postload_runs: 0,
    launched: Vec::new(),
});

/// The RGSS version the engine reports; the test runs `define` once for RGSS1
/// and once for RGSS3.
static VERSION: AtomicI32 = AtomicI32::new(1);

// --- the class table's stub (wave 1) -------------------------------------------

unsafe extern "C" fn rgss_version() -> c_int {
    VERSION.load(Ordering::SeqCst)
}

/* The exception classes are `susanoo_ruby::exceptions`' (`exceptions::define`
 * below makes them, as the engine's `defineExceptions` hook does), so this
 * table answers the RGSS version only. */
static STUB_ENGINE: EngineRuby = EngineRuby { rgss_version };

// --- this wave's table's stub --------------------------------------------------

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

unsafe extern "C" fn run_time() -> c_double {
    12.5
}
unsafe extern "C" fn version() -> *const c_char {
    c"2.4.2/abc1234".as_ptr()
}
unsafe extern "C" fn platform() -> i32 {
    2
}
unsafe extern "C" fn is_rosetta() -> i32 {
    0
}
unsafe extern "C" fn is_wine() -> i32 {
    0
}
unsafe extern "C" fn real_host_type() -> i32 {
    1
}
unsafe extern "C" fn system_language() -> *mut c_char {
    owned("pl_PL")
}
unsafe extern "C" fn user_name() -> *mut c_char {
    owned("tester")
}
unsafe extern "C" fn cpu_count() -> i32 {
    8
}
unsafe extern "C" fn system_ram() -> i32 {
    31397
}
unsafe extern "C" fn power(discharging: *mut i32, percent: *mut i32, seconds: *mut i32) {
    unsafe {
        *discharging = 0;
        *percent = 55;
        *seconds = -1;
    }
}
unsafe extern "C" fn game_title() -> *mut c_char {
    owned("Test Game")
}
unsafe extern "C" fn window_title() -> *mut c_char {
    owned("Test Game")
}
unsafe extern "C" fn user_conf_path() -> *mut c_char {
    owned("/tmp/susanoo-wave8-settings.json")
}
unsafe extern "C" fn editor_flags(debug: *mut i32, battle_test: *mut i32) {
    unsafe {
        *debug = 1;
        *battle_test = 0;
    }
}
unsafe extern "C" fn raw_settings() -> u64 {
    0
}
unsafe extern "C" fn raw_setting(_name: *const c_char) -> u64 {
    0
}
unsafe extern "C" fn data_directory() -> *mut c_char {
    owned("/tmp/susanoo-wave8-data")
}
unsafe extern "C" fn file_exists(name: *const c_char) -> i32 {
    i32::from(unsafe { text(name) } == "yes")
}
unsafe extern "C" fn desensitize(name: *const c_char) -> *mut c_char {
    owned(&unsafe { text(name) })
}
unsafe extern "C" fn mount(
    path: *const c_char,
    point: *const c_char,
    reload: i32,
    failure: *mut susanoo_ruby::engine_module::RubyFailure,
) {
    let name = unsafe { text(path) };
    let point = if point.is_null() {
        None
    } else {
        Some(unsafe { text(point) })
    };
    SEEN.lock()
        .unwrap()
        .mounts
        .push((name.clone(), point, reload));
    if name == "bad" {
        // Exception(PHYSFSError, "Failed to mount %s (%s)", path, "not found"):
        // the engine's Exception::Type, which Rust maps to the class.
        let failure = unsafe { &mut *failure };
        failure.class_index = 8;
        failure.message = owned("Failed to mount bad (not found)");
    }
}
unsafe extern "C" fn unmount(
    path: *const c_char,
    reload: i32,
    failure: *mut susanoo_ruby::engine_module::RubyFailure,
) {
    let name = unsafe { text(path) };
    SEEN.lock().unwrap().unmounts.push((name.clone(), reload));
    if name == "bad" {
        let failure = unsafe { &mut *failure };
        failure.class_index = 8;
        failure.message = owned("Failed to unmount bad (not found)");
    }
}
unsafe extern "C" fn reload_path_cache() {}
unsafe extern "C" fn set_default_font_family(family: *const c_char) {
    SEEN.lock()
        .unwrap()
        .font_families
        .push(unsafe { text(family) });
}
unsafe extern "C" fn request_window_rename(title: *const c_char) {
    SEEN.lock()
        .unwrap()
        .window_titles
        .push(unsafe { text(title) });
}
unsafe extern "C" fn request_settings_menu() {
    SEEN.lock().unwrap().settings_menu += 1;
}
unsafe extern "C" fn show_message_box(body: *const c_char) {
    SEEN.lock()
        .unwrap()
        .message_boxes
        .push(unsafe { text(body) });
}
unsafe extern "C" fn check_shutdown(_failure: *mut susanoo_ruby::engine_module::RubyFailure) {}
unsafe extern "C" fn check_reset(_failure: *mut susanoo_ruby::engine_module::RubyFailure) {}
unsafe extern "C" fn graphics_update(failure: *mut susanoo_ruby::engine_module::RubyFailure) {
    let updates = {
        let mut seen = SEEN.lock().unwrap();
        seen.graphics_updates += 1;
        seen.graphics_updates
    };
    if updates == 3 {
        // The host asked to stop: the binding's Exception(SystemExit, " ").
        let failure = unsafe { &mut *failure };
        failure.class_index = 6;
        failure.message = owned(" ");
    }
}
unsafe extern "C" fn run_postload_scripts() {
    SEEN.lock().unwrap().postload_runs += 1;
}
unsafe extern "C" fn rpg_module(length: *mut usize) -> *const c_char {
    unsafe { *length = 0 };
    ptr::null()
}
unsafe extern "C" fn debug(body: *const c_char) {
    SEEN.lock().unwrap().debug.push(unsafe { text(body) });
}
unsafe extern "C" fn no_csv() -> *const c_void {
    ptr::null()
}
unsafe extern "C" fn no_encoding() -> *const c_void {
    ptr::null()
}
unsafe extern "C" fn no_json() -> *const c_void {
    ptr::null()
}
unsafe extern "C" fn launch(command: *const c_char) -> i32 {
    SEEN.lock().unwrap().launched.push(unsafe { text(command) });
    0
}

static STUB_MODULE: EngineRubyModule = EngineRubyModule {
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

/// The messages the stub's message box was given since `from`.
fn boxes_since(from: usize) -> Vec<String> {
    let seen = SEEN.lock().unwrap();
    seen.message_boxes[from..].to_vec()
}

// --- the checks ----------------------------------------------------------------

#[test]
fn the_engine_module_behaves_as_the_cpp_did() {
    // SAFETY: the only Ruby VM in this test process, started on this thread and
    // kept until the process ends.
    let cleanup = unsafe { magnus::embed::init() };
    let ruby = &*cleanup;

    // The engine's exception classes, which are Rust's (RbData's table used to
    // define them): the engine's own `defineExceptions` hook is this call.
    susanoo_ruby::exceptions::define(ruby, 1).expect("exception classes");

    susanoo_ruby::engine::install(&STUB_ENGINE);
    susanoo_ruby::engine_module::install(&STUB_MODULE);
    susanoo_ruby::engine_module::define(ruby).expect("define");

    // System: the values the engine answers with, and the argument rules.
    assert_eq!(attempt(ruby, "System.platform"), "Linux");
    assert_eq!(attempt(ruby, "System::VERSION"), "2.4.2/abc1234");
    assert!(truth(ruby, "System::VERSION.frozen?"));
    assert!(truth(ruby, "System.is_linux?"));
    assert!(!truth(ruby, "System.is_windows?"));
    assert!(!truth(ruby, "System.is_mac?"));
    assert!(truth(ruby, "System.is_really_linux?"));
    assert_eq!(attempt(ruby, "System.user_language"), "pl_PL");
    assert_eq!(attempt(ruby, "System.user_name"), "tester");
    assert_eq!(attempt(ruby, "System.game_title"), "Test Game");
    assert_eq!(attempt(ruby, "System.nproc.to_s"), "8");
    assert_eq!(attempt(ruby, "System.memory.to_s"), "31397");
    // The custom data path, and it ends with the separator mkxp-z reports:
    // games concatenate a bare name onto it (`System.data_directory +
    // 'keybindings.mkxp1'`, Infinite Fusion's own copy). The host's value has no
    // slash of its own here, so the getter is what adds exactly one.
    assert_eq!(
        attempt(ruby, "System.data_directory"),
        "/tmp/susanoo-wave8-data/"
    );
    // `System.delta` counts microseconds, the unit and the function `mkxp-z`
    // defines (`SharedState::runTime` is `unsigned long long` microseconds);
    // `System.uptime` is the same clock in seconds, Susanoo's own addition.
    // Both read the *game's* clock, which fast-forward scales.
    assert_eq!(attempt(ruby, "System.delta.to_s"), "12500000.0");
    assert_eq!(attempt(ruby, "System.uptime.to_s"), "12.5");
    // No argument check in the C++: anything is accepted and ignored.
    assert_eq!(attempt(ruby, "System.delta(1, 'x').to_s"), "12500000.0");
    assert_eq!(attempt(ruby, "System.uptime(1, 'x').to_s"), "12.5");
    assert_eq!(attempt(ruby, "System.platform(1)"), "Linux");
    // The battery: an unknown figure is nil.
    assert_eq!(
        attempt(ruby, "System.power_state.inspect"),
        "{:seconds=>nil, :percent=>55, :discharging=>false}"
    );
    // rb_scan_args' messages name one number, or the range.
    assert_eq!(
        attempt(ruby, "System.window_title(1)"),
        "ArgumentError: wrong number of arguments (given 1, expected 0)"
    );
    assert_eq!(
        attempt(ruby, "System.mount"),
        "ArgumentError: wrong number of arguments (given 0, expected 1..3)"
    );
    assert_eq!(
        attempt(ruby, "System.mount('/a', nil, true, 4)"),
        "ArgumentError: wrong number of arguments (given 4, expected 1..3)"
    );
    assert_eq!(
        attempt(ruby, "System.unmount"),
        "ArgumentError: wrong number of arguments (given 0, expected 1..2)"
    );
    // SafeStringValue, not rb_get_args' type check: `to_str`, else Ruby's text.
    assert_eq!(
        attempt(ruby, "System.mount(1)"),
        "TypeError: no implicit conversion of Integer into String"
    );
    assert_eq!(
        attempt(ruby, "System.desensitize(1)"),
        "TypeError: no implicit conversion of Integer into String"
    );
    // rb_get_args' `z`: the type check first, with its own message.
    assert_eq!(
        attempt(ruby, "System.puts(1)"),
        "TypeError: Argument 0: Expected string"
    );

    // System.puts writes through Debug(), and answers nil.
    assert_eq!(
        attempt(ruby, "System.puts('SURFACE: probe').inspect"),
        "nil"
    );
    assert_eq!(
        SEEN.lock().unwrap().debug.last().cloned().unwrap(),
        "SURFACE: probe"
    );
    // A C string: the text stops at the first NUL, as RSTRING_PTR gave it.
    attempt(ruby, "System.puts(\"a\\0b\").inspect");
    assert_eq!(SEEN.lock().unwrap().debug.last().cloned().unwrap(), "a");

    // System.mount and System.unmount return the path they were given.
    let mounts_before = SEEN.lock().unwrap().mounts.len();
    assert_eq!(attempt(ruby, "System.mount('/a', 'b', false)"), "/a");
    assert_eq!(
        SEEN.lock().unwrap().mounts[mounts_before..].to_vec(),
        vec![("/a".to_string(), Some("b".to_string()), 0)]
    );
    // nil means "the defaults": no mountpoint, and reload true.
    assert_eq!(attempt(ruby, "System.mount('/a', nil)"), "/a");
    let last = SEEN.lock().unwrap().mounts.last().cloned().unwrap();
    assert_eq!(last, ("/a".to_string(), None, 1));
    assert_eq!(attempt(ruby, "System.unmount('/a')"), "/a");
    assert_eq!(
        SEEN.lock().unwrap().unmounts.last().cloned().unwrap(),
        ("/a".to_string(), 1)
    );
    // A failed mount raises the engine's PHYSFSError with the C++'s message.
    assert_eq!(
        attempt(ruby, "System.mount('bad')"),
        "PHYSFSError: Failed to mount bad (not found)"
    );
    assert_eq!(
        attempt(ruby, "System.unmount('bad')"),
        "PHYSFSError: Failed to unmount bad (not found)"
    );
    assert!(truth(ruby, "System.file_exist?('yes')"));
    assert!(!truth(ruby, "System.file_exist?('no')"));
    // The method answers nil; the assignment expression answers 'Arial'. (The
    // writer is the only method there: the C++ defines `default_font_family=`
    // and no reader.)
    assert_eq!(
        attempt(ruby, "System.default_font_family = 'Arial'"),
        "Arial"
    );
    assert_eq!(
        SEEN.lock().unwrap().font_families.last().cloned().unwrap(),
        "Arial"
    );

    // The window: the title is the engine's, the setter asks the loop.
    assert_eq!(attempt(ruby, "System.window_title"), "Test Game");
    assert_eq!(attempt(ruby, "System.window_title = 'probe'"), "probe");
    assert_eq!(
        SEEN.lock().unwrap().window_titles.last().cloned().unwrap(),
        "probe"
    );
    assert_eq!(attempt(ruby, "System.set_window_title('other')"), "other");
    assert_eq!(
        SEEN.lock().unwrap().window_titles.last().cloned().unwrap(),
        "other"
    );
    let menus = SEEN.lock().unwrap().settings_menu;
    assert_eq!(attempt(ruby, "System.show_settings.inspect"), "nil");
    assert_eq!(SEEN.lock().unwrap().settings_menu, menus + 1);

    // System.launch: the opener gets the quoted name; arguments are ignored and
    // the engine says so.
    assert_eq!(attempt(ruby, "System.launch('file.txt').inspect"), "nil");
    assert_eq!(
        SEEN.lock().unwrap().launched.last().cloned().unwrap(),
        "xdg-open \"file.txt\""
    );
    assert_eq!(
        attempt(ruby, "System.launch('file.txt', ['a']).inspect"),
        "nil"
    );
    assert_eq!(
        SEEN.lock().unwrap().debug.last().cloned().unwrap(),
        "xdg-open \"file.txt\" : Arguments are not supported with xdg-open. Ignoring."
    );

    // CFG: the argument count is `rb_scan_args`', checked before the settings
    // file is read (there is no JSON table here, so that is where it stops).
    assert_eq!(
        attempt(ruby, "CFG[]"),
        "ArgumentError: wrong number of arguments (given 0, expected 1)"
    );
    assert_eq!(
        attempt(ruby, "CFG[1]"),
        "TypeError: no implicit conversion of Integer into String"
    );
    assert!(truth(ruby, "CFG.respond_to?(:to_hash)"));

    // String#to_utf8 and String#to_utf8!: the host's conversion, which is not
    // installed here, so the engine's own error comes back.
    assert_eq!(
        attempt(ruby, "'abc'.to_utf8"),
        "MKXPError: No text encoding support"
    );
    assert_eq!(
        attempt(ruby, "'abc'.to_utf8(1)"),
        "ArgumentError: wrong number of arguments (given 1, expected 0)"
    );

    // print and p (RGSS1 and 2): a message box, not stdout.
    let boxes = SEEN.lock().unwrap().message_boxes.len();
    assert_eq!(attempt(ruby, "print(1, nil, 'a').inspect"), "nil");
    assert_eq!(boxes_since(boxes), vec!["1a"]);
    let boxes = SEEN.lock().unwrap().message_boxes.len();
    assert_eq!(attempt(ruby, "p(1, 'a').inspect"), "nil");
    assert_eq!(boxes_since(boxes), vec!["1\n\"a\"\n"]);
    // No arguments: an empty box, as the C++ showed.
    let boxes = SEEN.lock().unwrap().message_boxes.len();
    attempt(ruby, "print.inspect");
    assert_eq!(boxes_since(boxes), vec![""]);

    // Kernel#caller: Ruby's own, without the helper's frame and the eval's, and
    // with `:in '<main>'` blanked, as RMXP does.
    assert!(truth(
        ruby,
        "Kernel.respond_to?(:_mkxp_kernel_caller_alias)"
    ));
    assert_eq!(
        attempt(
            ruby,
            "def wave8_caller_probe; caller; end\n\
             def wave8_caller_a; wave8_caller_probe; end\n\
             def wave8_caller_b; wave8_caller_a; end\n\
             lines = wave8_caller_b\n\
             [lines.size, lines.grep(/wave8_caller_a/).size,\n\
              lines.grep(/<main>/).size,\n\
              lines.grep(/_mkxp_kernel_caller_alias/).size].join(':')"
        ),
        // The two frames that called the helper, and neither the eval's
        // `<main>` nor this helper's own frame.
        "2:1:0:0"
    );

    // RGSS1's globals: DEBUG, not TEST. (They are global variables, so
    // `defined?(MKXP)` without the `$` is nil — which the surface baseline has.)
    assert!(truth(ruby, "defined?($MKXP) == 'global-variable'"));
    assert!(truth(ruby, "defined?($DEBUG) == 'global-variable'"));
    assert!(truth(ruby, "defined?($TEST).nil?"));
    assert!(truth(ruby, "defined?($BTEST) == 'global-variable'"));
    assert_eq!(attempt(ruby, "$MKXP.inspect"), "true");
    assert_eq!(attempt(ruby, "$DEBUG.inspect"), "true");
    assert_eq!(attempt(ruby, "$BTEST.inspect"), "false");
    assert!(truth(ruby, "defined?(RGSS_VERSION).nil?"));

    // RGSS3 defines the other Kernel methods, on the same VM.
    VERSION.store(3, Ordering::SeqCst);
    susanoo_ruby::engine_module::define(ruby).expect("define RGSS3");
    assert!(truth(ruby, "defined?(RGSS_VERSION) == 'constant'"));
    assert_eq!(attempt(ruby, "RGSS_VERSION"), "3.0.1");
    assert!(truth(ruby, "Kernel.respond_to?(:rgss_main)"));

    let boxes = SEEN.lock().unwrap().message_boxes.len();
    assert_eq!(attempt(ruby, "msgbox(1, 'a').inspect"), "nil");
    assert_eq!(boxes_since(boxes), vec!["1a"]);
    let boxes = SEEN.lock().unwrap().message_boxes.len();
    attempt(ruby, "msgbox_p(1, 'a').inspect");
    assert_eq!(boxes_since(boxes), vec!["1\n\"a\"\n"]);

    // Audio and Graphics answer a reset; rgss_main runs the block again while
    // the block raises the engine's Reset.
    assert!(truth(
        ruby,
        "module Audio; def self.__reset__; $wave8_resets = ($wave8_resets || 0) + 1; end; end; \
         module Graphics; def self.__reset__; $wave8_gresets = ($wave8_gresets || 0) + 1; end; end; \
         true"
    ));
    let postload_runs = SEEN.lock().unwrap().postload_runs;
    assert_eq!(
        attempt(
            ruby,
            "$wave8_calls = 0\n\
             rgss_main do\n\
               $wave8_calls += 1\n\
               raise Reset if $wave8_calls < 3\n\
             end\n\
             \"#{$wave8_calls}:#{$wave8_resets}:#{$wave8_gresets}\""
        ),
        // Three runs of the block, two resets, each one resetting Audio and
        // Graphics (processReset's "Audio.__reset__; Graphics.__reset__;").
        "3:2:2"
    );
    assert_eq!(SEEN.lock().unwrap().postload_runs, postload_runs + 1);

    // Anything but a reset leaves rgss_main, and the exception is the block's.
    assert_eq!(
        attempt(ruby, "rgss_main { raise ArgumentError, 'boom' }"),
        "ArgumentError: boom"
    );

    // rgss_stop frames until the host stops the game: the engine's third frame
    // raises SystemExit (" "), which the game gets.
    let updates = SEEN.lock().unwrap().graphics_updates;
    assert_eq!(attempt(ruby, "rgss_stop"), "SystemExit:  ");
    assert_eq!(SEEN.lock().unwrap().graphics_updates, updates + 3);
}
