//! The classes in a real VM: the same Ruby 3.1 the engine embeds.
//!
//! The engine's objects are not here, so the engine's table is a stub: every
//! object reads as disposed (`data_of` is NULL) and nothing is stored. What is
//! checked is what Rust owns: the class names and their method tables (arity
//! -1 everywhere, as the C++ defines them), the argument rules and messages,
//! and the order of checks (disposal before arguments).
//!
//! One VM per process, so every check runs from this one test.

use std::ffi::{c_char, c_void};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use magnus::Value;
use susanoo_ruby::audio::EngineAudio;
use susanoo_ruby::engine::EngineRuby;
use susanoo_ruby::input::EngineInput;

/// What the stub saw: the values Rust handed `make`, the last channel write,
/// the last table write, and the table's dimensions.
#[derive(Default)]
struct Seen {
    made: Vec<f64>,
    last_channel: Option<(i32, f64)>,
    last_table_set: Option<(i32, i32, i32, i32)>,
    dims: [i32; 3],
    destroyed: usize,
    assignments: usize,
    copies: usize,
}

static SEEN: Mutex<Seen> = Mutex::new(Seen {
    made: Vec::new(),
    last_channel: None,
    last_table_set: None,
    dims: [0; 3],
    destroyed: 0,
    assignments: 0,
    copies: 0,
});

/// The stand-in object the stub hands out: a real address, so a `Handle` can
/// be made of it. Nothing ever reads or writes through it (the stub keeps its
/// state in `SEEN`).
static OBJECT: u8 = 0;

unsafe extern "C" fn rgss_version() -> i32 {
    3
}

/// Whether the stub answers the class's default object when `make` is asked for
/// no values (the C++ `allocateColor` made one with `colorNew()`). It is off for
/// the value classes' own assertions above, which pin the "no object" state a
/// NULL allocator leaves; it is on for a scene element's `initialize`, which
/// makes its `src_rect`, colour and tone that way (`Sprite`'s, as `Plane`'s).
static MAKE_DEFAULTS: AtomicBool = AtomicBool::new(false);

/// The host's value objects, as the value classes reach them: an object made
/// from values gets the stand-in handle, and so does a default one once
/// [`MAKE_DEFAULTS`] is on.
struct StubValues;

impl susanoo_ruby::values::ValueObjects for StubValues {
    fn channel(&self, _object: susanoo_ruby::values::Handle, index: i32) -> f64 {
        let _ = index;
        0.0
    }
    fn set_channel(&self, _object: susanoo_ruby::values::Handle, index: i32, value: f64) {
        SEEN.lock().unwrap().last_channel = Some((index, value));
    }
    fn set_all(&self, _object: susanoo_ruby::values::Handle, values: [f64; 4]) {
        SEEN.lock().unwrap().made = values.to_vec();
    }
    fn assign(&self, _object: susanoo_ruby::values::Handle, _other: susanoo_ruby::values::Handle) {
        SEEN.lock().unwrap().assignments += 1;
    }
    fn make(
        &self,
        kind: susanoo_ruby::engine::Kind,
        values: Option<[f64; 4]>,
    ) -> Option<susanoo_ruby::values::Handle> {
        match values {
            Some(values) => {
                let mut seen = SEEN.lock().unwrap();
                seen.made = values.to_vec();
                if kind == susanoo_ruby::engine::Kind::Table {
                    // `Table.new(x, y, z)`: the stub's table is the sizes it
                    // was made with (`table_size` reads them back).
                    seen.dims = [values[0] as i32, values[1] as i32, values[2] as i32];
                }
            }
            None if MAKE_DEFAULTS.load(Ordering::SeqCst) => {}
            // A default object refused: the state an `Object#allocate` with no
            // host object is in.
            None => return None,
        }
        // SAFETY: a static address, never read through; the stub is the only
        // thing that ever sees this handle.
        unsafe {
            susanoo_ruby::values::Handle::from_raw(
                kind,
                std::ptr::addr_of!(OBJECT) as *mut std::ffi::c_void,
            )
        }
    }
    fn copy(&self, other: susanoo_ruby::values::Handle) -> Option<susanoo_ruby::values::Handle> {
        SEEN.lock().unwrap().copies += 1;
        // A copy is another handle of the same class (the stub keeps no state).
        // SAFETY: the same static address, never read through.
        unsafe {
            susanoo_ruby::values::Handle::from_raw(
                other.kind(),
                std::ptr::addr_of!(OBJECT) as *mut std::ffi::c_void,
            )
        }
    }
    fn equal(
        &self,
        _one: susanoo_ruby::values::Handle,
        _other: susanoo_ruby::values::Handle,
    ) -> bool {
        false
    }
    fn rect_empty(&self, _object: susanoo_ruby::values::Handle) {}
    unsafe fn destroy(&self, _object: susanoo_ruby::values::Handle) {
        SEEN.lock().unwrap().destroyed += 1;
    }
    fn marshal_size(&self, _object: susanoo_ruby::values::Handle) -> i32 {
        0
    }
    fn marshal_write(&self, _object: susanoo_ruby::values::Handle, _out: &mut [u8]) -> i32 {
        -1
    }
    fn marshal_read(
        &self,
        _kind: susanoo_ruby::engine::Kind,
        _data: &[u8],
    ) -> Option<susanoo_ruby::values::Handle> {
        None
    }
    /// The stub table: a cell's value is 7 for every cell inside the
    /// dimensions.
    fn table_get(&self, _table: susanoo_ruby::values::Handle, x: i32, y: i32, z: i32) -> i16 {
        let dims = SEEN.lock().unwrap().dims;
        if x >= 0 && y >= 0 && z >= 0 && x < dims[0] && y < dims[1] && z < dims[2] {
            7
        } else {
            0
        }
    }
    fn table_set(&self, _table: susanoo_ruby::values::Handle, value: i32, x: i32, y: i32, z: i32) {
        SEEN.lock().unwrap().last_table_set = Some((value, x, y, z));
    }
    fn table_size(&self, _table: susanoo_ruby::values::Handle) -> [i32; 3] {
        SEEN.lock().unwrap().dims
    }
    fn table_resize(&self, _table: susanoo_ruby::values::Handle, x: i32, y: i32, z: i32) {
        SEEN.lock().unwrap().dims = [x, y, z];
    }
}

static STUB_VALUES: StubValues = StubValues;

// The Audio and Input tables. The VM test answers fixed values: what is checked
// is what Rust does with them (the return types, the arguments it passes, the
// status it turns into an exception).
/// The last `bgm_play` call the engine received: volume, pitch, track and the
/// name it was given. The VM test reads them back to check what Rust passed.
static LAST_BGM: std::sync::Mutex<(i32, i32, i32, String)> =
    std::sync::Mutex::new((0, 0, 0, String::new()));

unsafe extern "C" fn a_ok_str(name: *const c_char, v: i32, p: i32, _pos: f64, t: i32) -> i32 {
    let text = unsafe { std::ffi::CStr::from_ptr(name) }
        .to_string_lossy()
        .into_owned();
    *LAST_BGM.lock().unwrap() = (v, p, t, text);
    0
}
unsafe extern "C" fn a_track(_t: i32) -> i32 {
    0
}
unsafe extern "C" fn a_fade(_ms: i32, _t: i32) -> i32 {
    0
}
unsafe extern "C" fn a_volume(_t: i32, out: *mut i32) -> i32 {
    unsafe { *out = 77 };
    0
}
unsafe extern "C" fn a_set_volume(_v: i32, _t: i32) -> i32 {
    0
}
unsafe extern "C" fn a_pos(_t: i32, out: *mut f64) -> i32 {
    unsafe { *out = 1.5 };
    0
}
unsafe extern "C" fn a_bgs_play(_name: *const c_char, _v: i32, _p: i32, _pos: f64) -> i32 {
    0
}
unsafe extern "C" fn a_none() -> i32 {
    0
}
unsafe extern "C" fn a_fail() -> i32 {
    // MKXPError: status 1 + RbException::MKXP (4).
    5
}
unsafe extern "C" fn a_fade1(_ms: i32) -> i32 {
    0
}
unsafe extern "C" fn a_bgs_pos(out: *mut f64) -> i32 {
    unsafe { *out = 2.25 };
    0
}
unsafe extern "C" fn a_me_play(_name: *const c_char, _v: i32, _p: i32) -> i32 {
    0
}
unsafe extern "C" fn a_error() -> *const c_char {
    c"the stub failed".as_ptr()
}

static AUDIO_STUB: EngineAudio = EngineAudio {
    bgm_play: a_ok_str,
    bgm_stop: a_track,
    bgm_fade: a_fade,
    bgm_volume: a_volume,
    bgm_set_volume: a_set_volume,
    bgm_pos: a_pos,
    bgs_play: a_bgs_play,
    bgs_stop: a_fail,
    bgs_fade: a_fade1,
    bgs_pos: a_bgs_pos,
    me_play: a_me_play,
    me_stop: a_none,
    me_fade: a_fade1,
    se_play: a_me_play,
    se_stop: a_none,
    setup_midi: a_none,
    reset: a_none,
    error: a_error,
};

unsafe extern "C" fn i_zero() -> i32 {
    0
}
unsafe extern "C" fn i_one() -> i32 {
    1
}
unsafe extern "C" fn i_button_zero(_b: i32) -> i32 {
    0
}
unsafe extern "C" fn i_button(_b: i32) -> i32 {
    1
}
unsafe extern "C" fn i_key(_c: i32, _v: i32) -> i32 {
    1
}
unsafe extern "C" fn i_count(_b: i32) -> u32 {
    7
}
/// The last (code, isVKey) the engine's key count received.
static LAST_KEY: std::sync::Mutex<(i32, i32)> = std::sync::Mutex::new((0, 0));

unsafe extern "C" fn i_key_count(c: i32, v: i32) -> u32 {
    *LAST_KEY.lock().unwrap() = (c, v);
    9
}
unsafe extern "C" fn i_time(_b: i32) -> f64 {
    0.5
}
unsafe extern "C" fn i_key_time(_c: i32, _v: i32) -> f64 {
    0.25
}
unsafe extern "C" fn i_name(_name: *const c_char) -> i32 {
    // "A" is pad 0 and key 4 in the engine's maps; an unknown name is 0.
    0
}
unsafe extern "C" fn i_delta() -> f64 {
    0.125
}
unsafe extern "C" fn i_dir() -> i32 {
    6
}
unsafe extern "C" fn i_update_fail() -> i32 {
    // The shutdown exception: MKXPError (status 1 + 4 = 5).
    5
}
unsafe extern "C" fn i_raw_keys(length: *mut usize) -> *const u8 {
    static KEYS: [u8; 3] = [1, 0, 1];
    unsafe { *length = KEYS.len() };
    KEYS.as_ptr()
}
unsafe extern "C" fn i_raw_pad(length: *mut usize) -> *const u8 {
    static PAD: [u8; 2] = [0, 1];
    unsafe { *length = PAD.len() };
    PAD.as_ptr()
}
unsafe extern "C" fn i_raw_axes(length: *mut usize) -> *const i16 {
    static AXES: [i16; 2] = [32767, -32767];
    unsafe { *length = AXES.len() };
    AXES.as_ptr()
}
unsafe extern "C" fn i_connected() -> i32 {
    0
}
unsafe extern "C" fn i_name_text() -> *const c_char {
    c"".as_ptr()
}
unsafe extern "C" fn i_power() -> i32 {
    -1
}
unsafe extern "C" fn i_axis(_axis: i32) -> i16 {
    16384
}
unsafe extern "C" fn i_text_mode() -> i32 {
    0
}
unsafe extern "C" fn i_set_text_mode(_mode: i32) -> i32 {
    0
}
unsafe extern "C" fn i_take_text() -> *const c_char {
    c"typed".as_ptr()
}
unsafe extern "C" fn i_clipboard_fail() -> i32 {
    // RuntimeError: status 1 + 10 = 11.
    11
}
unsafe extern "C" fn i_clipboard_set_fail(_text: *const c_char) -> i32 {
    11
}
unsafe extern "C" fn i_error() -> *const c_char {
    c"the host has no clipboard".as_ptr()
}
unsafe extern "C" fn i_rgss() -> i32 {
    3
}

static INPUT_STUB: EngineInput = EngineInput {
    update: i_update_fail,
    delta: i_delta,
    button_pressed: i_button,
    button_triggered: i_button,
    button_repeated: i_button,
    button_released: i_button_zero,
    button_count: i_count,
    button_repeat_time: i_time,
    key_pressed: i_key,
    key_triggered: i_key,
    key_repeated: i_key,
    key_released: i_key,
    key_count: i_key_count,
    key_repeat_time: i_key_time,
    scancode_of: i_name,
    controller_button_of: i_name,
    dir4: i_dir,
    dir8: i_dir,
    mouse_x: i_zero,
    mouse_y: i_zero,
    scroll_v: i_zero,
    mouse_in_window: i_one,
    raw_key_states: i_raw_keys,
    raw_button_states: i_raw_pad,
    raw_axes: i_raw_axes,
    controller_connected: i_connected,
    controller_name: i_name_text,
    controller_power_level: i_power,
    controller_axis: i_axis,
    controller_pressed_ex: i_button,
    controller_triggered_ex: i_button,
    controller_repeated_ex: i_button,
    controller_released_ex: i_button,
    controller_repeat_count: i_count,
    controller_repeat_time: i_time,
    text_input_mode: i_text_mode,
    set_text_input_mode: i_set_text_mode,
    take_text: i_take_text,
    clipboard_get: i_clipboard_fail,
    clipboard_set: i_clipboard_set_fail,
    error: i_error,
    rgss_version: i_rgss,
};

/* The engine's exceptions are Rust's now (`susanoo_ruby::exceptions`, which
 * `define` calls), so the table has nothing to answer for them: only the RGSS
 * version is the engine's. */
static STUB: EngineRuby = EngineRuby { rgss_version };

// --- the engine's own modules (wave 8) -----------------------------------------
//
// `define` also defines System, CFG and the Kernel methods the engine adds, and
// their definitions depend on what the engine answers (the RGSS version, the
// version string, the editor flags). The table is a stub too; none of these
// checks calls a method of the engine's own modules, so it only has to answer
// what `define` reads.

unsafe extern "C" fn module_rgss_version() -> i32 {
    3
}
unsafe extern "C" fn module_version() -> *const c_char {
    c"2.4.2/test".as_ptr()
}
unsafe extern "C" fn module_platform() -> i32 {
    2
}
unsafe extern "C" fn zero_i32() -> i32 {
    0
}
unsafe extern "C" fn no_double() -> f64 {
    0.0
}
unsafe extern "C" fn no_text() -> *mut c_char {
    std::ptr::null_mut()
}
unsafe extern "C" fn text_of(_name: *const c_char) -> *mut c_char {
    std::ptr::null_mut()
}
unsafe extern "C" fn no_flags(_a: *mut i32, _b: *mut i32) {}
unsafe extern "C" fn no_power(_d: *mut i32, _p: *mut i32, _s: *mut i32) {}
unsafe extern "C" fn no_json() -> u64 {
    0
}
unsafe extern "C" fn no_json_of(_name: *const c_char) -> u64 {
    0
}
unsafe extern "C" fn no_file(_name: *const c_char) -> i32 {
    0
}
unsafe extern "C" fn no_mount(
    _path: *const c_char,
    _point: *const c_char,
    _reload: i32,
    _failure: *mut susanoo_ruby::engine_module::RubyFailure,
) {
}
unsafe extern "C" fn no_unmount(
    _path: *const c_char,
    _reload: i32,
    _failure: *mut susanoo_ruby::engine_module::RubyFailure,
) {
}
unsafe extern "C" fn nothing() {}
unsafe extern "C" fn nothing_text(_text: *const c_char) {}
unsafe extern "C" fn no_failure(_failure: *mut susanoo_ruby::engine_module::RubyFailure) {}
unsafe extern "C" fn no_rpg(_length: *mut usize) -> *const c_char {
    std::ptr::null()
}
unsafe extern "C" fn no_table() -> *const c_void {
    std::ptr::null()
}
unsafe extern "C" fn free_text(_text: *mut c_char) {}
unsafe extern "C" fn launched(_command: *const c_char) -> i32 {
    0
}

static STUB_MODULE: susanoo_ruby::engine_module::EngineRubyModule =
    susanoo_ruby::engine_module::EngineRubyModule {
        rgss_version: module_rgss_version,
        run_time: no_double,
        version: module_version,
        platform: module_platform,
        is_rosetta: zero_i32,
        is_wine: zero_i32,
        real_host_type: zero_i32,
        system_language: no_text,
        user_name: no_text,
        cpu_count: zero_i32,
        system_ram: zero_i32,
        power: no_power,
        game_title: no_text,
        window_title: no_text,
        user_conf_path: no_text,
        editor_flags: no_flags,
        raw_settings: no_json,
        raw_setting: no_json_of,
        data_directory: no_text,
        file_exists: no_file,
        desensitize: text_of,
        mount: no_mount,
        unmount: no_unmount,
        reload_path_cache: nothing,
        set_default_font_family: nothing_text,
        request_window_rename: nothing_text,
        request_settings_menu: nothing,
        show_message_box: nothing_text,
        check_shutdown: no_failure,
        check_reset: no_failure,
        graphics_update: no_failure,
        run_postload_scripts: nothing,
        rpg_module: no_rpg,
        debug: nothing_text,
        csv: no_table,
        encoding: no_table,
        json: no_table,
        free_string: free_text,
        launch: launched,
    };
/* Font and Graphics (`crates/susanoo-ruby/src/font.rs`,
 * `susanoo-host-ruby-graphics.h`). Font is Rust's entirely now — the typed
 * data, the allocator, the object and its colours — so the stub is its registry:
 * the attributes, the object ids and one stand-in colour. A Ruby Font that never
 * went through `initialize` holds no font, which is why `Font.allocate` reads as
 * disposed; a `Font.new` object holds one, and its size and flags live in the
 * statics below. Graphics answers nothing. */

static FONT_SIZE: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);
static FONT_FLAGS: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);
static FONT_DEFAULT_SIZE: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(22);
/// The id the next stub Font object gets; the ids themselves name nothing.
static FONT_OBJECTS: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);
/// Non-null stand-ins for colours: the stub's `ValueObjects` reads nothing
/// through a handle, and the free function only counts. One cell per (object,
/// out colour) — object 0 is the class — so a test can tell two Font objects'
/// colours apart, as the host gives each object its own.
static FONT_COLORS: [u8; 16] = [0; 16];

/// The stand-in colour of an object (`object` 0 is the class default).
fn font_color(object: i32, out_color: bool) -> susanoo_ruby::values::Handle {
    let slot = ((object.unsigned_abs() as usize) * 2 + usize::from(out_color)) % FONT_COLORS.len();
    // SAFETY: an address inside a static, never read through (`StubValues`).
    let pointer = unsafe { FONT_COLORS.as_ptr().add(slot) as *mut c_void };
    // SAFETY: as above.
    unsafe { susanoo_ruby::values::Handle::from_raw(susanoo_ruby::engine::Kind::Color, pointer) }
        .expect("a static address is not null")
}

/// The host's font registry, as the Font methods reach it: the same state the
/// stub kept for the round trips below, behind the trait, plus the objects'
/// lifetime (the ids the allocator hands out and the registry releases).
struct StubRegistry;

impl susanoo_ruby::font::FontRegistry for StubRegistry {
    fn set_name(
        &self,
        _object: i32,
        _names: &[Vec<u8>],
    ) -> Result<(), susanoo_ruby::font::FontFailure> {
        Ok(())
    }
    fn size(&self, _object: i32) -> Result<i32, susanoo_ruby::font::FontFailure> {
        Ok(FONT_SIZE.load(std::sync::atomic::Ordering::Relaxed))
    }
    fn set_size(&self, _object: i32, value: i32) -> Result<(), susanoo_ruby::font::FontFailure> {
        FONT_SIZE.store(value, std::sync::atomic::Ordering::Relaxed);
        Ok(())
    }
    fn flag(
        &self,
        _object: i32,
        which: susanoo_ruby::font::Flag,
    ) -> Result<bool, susanoo_ruby::font::FontFailure> {
        Ok((FONT_FLAGS.load(std::sync::atomic::Ordering::Relaxed) >> flag_bit(which)) & 1 != 0)
    }
    fn set_flag(
        &self,
        _object: i32,
        which: susanoo_ruby::font::Flag,
        value: bool,
    ) -> Result<(), susanoo_ruby::font::FontFailure> {
        let mut flags = FONT_FLAGS.load(std::sync::atomic::Ordering::Relaxed);
        if value {
            flags |= 1 << flag_bit(which);
        } else {
            flags &= !(1 << flag_bit(which));
        }
        FONT_FLAGS.store(flags, std::sync::atomic::Ordering::Relaxed);
        Ok(())
    }
    fn default_size(&self) -> Result<i32, susanoo_ruby::font::FontFailure> {
        Ok(FONT_DEFAULT_SIZE.load(std::sync::atomic::Ordering::Relaxed))
    }
    fn set_default_size(&self, value: i32) -> Result<(), susanoo_ruby::font::FontFailure> {
        FONT_DEFAULT_SIZE.store(value, std::sync::atomic::Ordering::Relaxed);
        Ok(())
    }
    fn default_flag(
        &self,
        _which: susanoo_ruby::font::Flag,
    ) -> Result<bool, susanoo_ruby::font::FontFailure> {
        Ok(false)
    }
    fn set_default_flag(
        &self,
        _which: susanoo_ruby::font::Flag,
        _value: bool,
    ) -> Result<(), susanoo_ruby::font::FontFailure> {
        Ok(())
    }
    fn set_default_name(&self, _names: &[Vec<u8>]) -> Result<(), susanoo_ruby::font::FontFailure> {
        Ok(())
    }
    fn does_exist(&self, _name: &[u8]) -> Result<bool, susanoo_ruby::font::FontFailure> {
        Ok(false)
    }
    fn create_object(&self, size: i32) -> Option<i32> {
        FONT_SIZE.store(size, std::sync::atomic::Ordering::Relaxed);
        Some(FONT_OBJECTS.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1)
    }
    fn clone_object(&self, _source: i32) -> Option<i32> {
        Some(FONT_OBJECTS.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1)
    }
    fn assign_object(&self, _object: i32, _other: i32) {}
    fn destroy_object(&self, _object: i32) {}
    fn color(&self, object: i32, out_color: bool) -> Option<susanoo_ruby::values::Handle> {
        Some(font_color(object, out_color))
    }
    fn set_color(&self, _object: i32, _out_color: bool, _color: susanoo_ruby::values::Handle) {}
    fn init_dyn_attribs(&self, _object: i32, _rgss_version: i32) {}
    fn default_color(&self, out_color: bool) -> Option<susanoo_ruby::values::Handle> {
        Some(font_color(0, out_color))
    }
    fn set_default_color(&self, _out_color: bool, _color: susanoo_ruby::values::Handle) {}
    fn init_default_dyn_attribs(&self, _rgss_version: i32) {}
    fn initial_default_names(&self) -> Vec<String> {
        vec!["Arial".to_string()]
    }
}

static FONT_REGISTRY: StubRegistry = StubRegistry;

/// The bit of an attribute in the stub's flags word.
fn flag_bit(which: susanoo_ruby::font::Flag) -> i32 {
    use susanoo_ruby::font::Flag;
    match which {
        Flag::Bold => 0,
        Flag::Italic => 1,
        Flag::Shadow => 2,
        Flag::Outline => 3,
    }
}

/// The engine's one Graphics call, as the stub: every operation runs, the frame
/// rate reads 40 (the C++ default) and every other answer is 0. Nothing fails,
/// so the failure channel is never used here.
unsafe extern "C" fn graphics_call(
    op: i32,
    a: f64,
    _b: f64,
    _c: f64,
    _name: *const std::ffi::c_char,
    out: *mut f64,
    _failure: *mut susanoo_ruby::engine_module::RubyFailure,
) -> i32 {
    use susanoo_ruby::graphics::{op, property};
    if out.is_null() {
        return 0;
    }
    let value = match op {
        op::GET_PROPERTY if a as i32 == property::FRAME_RATE => 40.0,
        op::GET_PROPERTY => 0.0,
        op::DELTA | op::AVERAGE_FRAME_RATE => 0.0,
        op::WIDTH | op::HEIGHT | op::DISPLAY_WIDTH | op::DISPLAY_HEIGHT => 0.0,
        op::SNAP_TO_BITMAP => 0.0,
        _ => return 0,
    };
    // SAFETY: `out` is the caller's answer slot, checked above.
    unsafe { *out = value };
    0
}

static GRAPHICS_STUB: susanoo_ruby::graphics::EngineRubyGraphics =
    susanoo_ruby::graphics::EngineRubyGraphics {
        call: graphics_call,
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

// --- The Bitmap store: a stub host in which no bitmap ever exists -------------
//
// `Bitmap.allocate` holds no handle, and making one fails, so the checks below
// see what Rust does around the host: argument order, the disposed message, and
// the failure's class.

struct BitmapStub;

impl susanoo_ruby::bitmap::Bitmaps for BitmapStub {
    fn run(
        &self,
        _id: i32,
        packet: &susanoo_ruby::bitmap::Request,
    ) -> Result<susanoo_ruby::bitmap::Reply, String> {
        use susanoo_ruby::bitmap::{Reply, op};
        match packet.op {
            op::CREATE | op::LOAD | op::CLONE => Err("stub failure".into()),
            // No file can be found in this host: the name is Errno::ENOENT.
            op::LOAD_NAME => {
                let mut reply = Reply::default();
                reply.values[1] = susanoo_ruby::bitmap::named::NO_FILE;
                Ok(reply)
            }
            op::INFO => {
                // `Bitmap.max_size` asks with id 0.
                let mut reply = Reply::default();
                reply.values[0] = 512.0;
                Ok(reply)
            }
            // 0: not alive, so every check of a bitmap's state says disposed.
            _ => Ok(Reply::default()),
        }
    }
    fn knobs(&self) -> susanoo_ruby::bitmap::Knobs {
        susanoo_ruby::bitmap::Knobs::default()
    }
    fn frame_rate(&self) -> i32 {
        40
    }
    fn default_font(&self) -> i32 {
        1
    }
}

static BITMAP_STUB: BitmapStub = BitmapStub;

/// The Bitmap checks: what Rust raises, and in which order, against the stub
/// engine (every bitmap has no data, and creating one fails with "stub failure").
fn bitmap_checks(ruby: &magnus::Ruby) {
    // Construction: argument rules first, then the engine's failure.
    assert_eq!(
        raised(ruby, "Bitmap.new"),
        "ArgumentError: wrong number of arguments"
    );
    assert_eq!(
        raised(ruby, "Bitmap.new(1)"),
        "TypeError: Argument 0: Expected string"
    );
    assert_eq!(
        raised(ruby, "Bitmap.new(1, 'x')"),
        "TypeError: Argument 1: Expected fixnum"
    );
    assert_eq!(raised(ruby, "Bitmap.new(8, 4)"), "MKXPError: stub failure");
    // A name no file can mean: the engine's NoFileError, Errno::ENOENT with the
    // name (the stub host has no file, so none opens).
    assert_eq!(
        raised(ruby, "Bitmap.new('/no/such.png')"),
        "Errno::ENOENT: No such file or directory - /no/such.png"
    );
    // Extra arguments are ignored, as the measured C++ build does.
    assert_eq!(
        raised(ruby, "Bitmap.new(8, 4, 9)"),
        "MKXPError: stub failure"
    );

    // The receiver's object is read before the arguments (except where the C++
    // reads its arguments first: playing=, goto_and_*, raw_data=, to_file).
    assert_eq!(
        raised(ruby, "Bitmap.allocate.width"),
        "RGSSError: disposed bitmap"
    );
    assert_eq!(
        raised(ruby, "Bitmap.allocate.blt"),
        "RGSSError: disposed bitmap"
    );
    assert_eq!(
        raised(ruby, "Bitmap.allocate.fill_rect(1)"),
        "RGSSError: disposed bitmap"
    );
    assert_eq!(
        raised(ruby, "Bitmap.allocate.set_pixel(1)"),
        "RGSSError: disposed bitmap"
    );
    assert_eq!(
        raised(ruby, "Bitmap.allocate.font = 1"),
        "RGSSError: disposed bitmap"
    );
    assert_eq!(
        raised(ruby, "Bitmap.allocate.hires = 1"),
        "RGSSError: disposed bitmap"
    );
    assert_eq!(
        raised(ruby, "Bitmap.allocate.snap_to_bitmap"),
        "RGSSError: disposed bitmap"
    );
    assert_eq!(
        raised(ruby, "Bitmap.allocate.clone"),
        "RGSSError: disposed bitmap"
    );
    assert_eq!(
        raised(ruby, "Bitmap.allocate.font"),
        "RGSSError: disposed bitmap"
    );
    assert_eq!(
        raised(ruby, "Bitmap.allocate._kgl_shadow_shader_h(1, 2, 3, true)"),
        "RGSSError: disposed bitmap"
    );

    // Arguments read first: the C++ order for these methods.
    assert_eq!(
        raised(ruby, "Bitmap.allocate.playing = 1"),
        "TypeError: Argument 0: Expected bool"
    );
    assert_eq!(
        raised(ruby, "Bitmap.allocate.goto_and_stop('x')"),
        "TypeError: Argument 0: Expected fixnum"
    );
    assert_eq!(
        raised(ruby, "Bitmap.allocate.raw_data = 1"),
        "TypeError: no implicit conversion of Integer into String"
    );
    assert_eq!(
        raised(ruby, "Bitmap.allocate.to_file(1)"),
        "TypeError: no implicit conversion of Integer into String"
    );

    // Argument counts that rb_check_argc refuses (the "(N for M)" form).
    assert_eq!(
        raised(ruby, "Bitmap.allocate.mega?(1)"),
        "ArgumentError: wrong number of arguments (1 for 0)"
    );
    assert_eq!(
        raised(ruby, "Bitmap.allocate.frame_rate(1)"),
        "ArgumentError: wrong number of arguments (1 for 0)"
    );
    assert_eq!(
        raised(ruby, "Bitmap.max_size(1)"),
        "ArgumentError: wrong number of arguments (1 for 0)"
    );
    assert_eq!(raised(ruby, "Bitmap.max_size"), "ok");

    // Frames: the source is a Bitmap, and one with no object is disposed.
    assert_eq!(
        raised(ruby, "Bitmap.allocate.add_frame(1)"),
        "TypeError: Can't convert Integer into Bitmap"
    );
    assert_eq!(
        raised(ruby, "Bitmap.allocate.add_frame(Bitmap.allocate)"),
        "RGSSError: disposed bitmap"
    );
    assert_eq!(
        raised(ruby, "Bitmap.allocate.add_frame"),
        "ArgumentError: wrong number of arguments (given 0, expected 1..2)"
    );

    // Rectangles and colours are checked as their classes say.
    assert_eq!(
        raised(ruby, "Bitmap.allocate.clear_rect(1)"),
        "RGSSError: disposed bitmap"
    );

    // The methods are arity -1, so the scan decides, as the C++ defined them.
    assert!(
        ruby.eval::<bool>("Bitmap.instance_method(:blt).arity == -1")
            .unwrap()
    );
    assert!(
        ruby.eval::<bool>("Bitmap.instance_method(:font=).arity == -1")
            .unwrap()
    );
    assert!(ruby.eval::<bool>("Bitmap.respond_to?(:max_size)").unwrap());
    // dispose and disposed? are Rust's now, with the pair disposable-binding.h
    // had: an object with no handle is disposed, and dispose is harmless.
    assert!(ruby.eval::<bool>("Bitmap.allocate.disposed?").unwrap());
    assert_eq!(raised(ruby, "Bitmap.allocate.dispose"), "ok");
}

#[test]
fn the_classes_behave_as_the_cpp_did() {
    // SAFETY: the only Ruby VM in this test process, started on this thread
    // and kept until the process ends.
    let cleanup = unsafe { magnus::embed::init() };
    let ruby = &*cleanup;
    susanoo_ruby::audio::install(&AUDIO_STUB);
    susanoo_ruby::input::install(&INPUT_STUB);
    susanoo_ruby::bitmap::install(&BITMAP_STUB);
    susanoo_ruby::engine_module::install(&STUB_MODULE);
    susanoo_ruby::font::install_registry(&FONT_REGISTRY);
    susanoo_ruby::graphics::install(&GRAPHICS_STUB);
    // The scene elements' engine calls, before the classes are defined.
    susanoo_ruby::scene::install(&SCENE_STUB);
    // `Sprite`'s own, which the class reaches through its trait.
    susanoo_ruby::sprite::install(&SPRITE_STUB);
    susanoo_ruby::viewport::install(&VIEWPORT_STUB);
    // And both `Tilemap`s', which share one trait implementation too.
    susanoo_ruby::tilemap::install(&TILEMAP_STUB);
    // And both `Window`s', which share one trait implementation.
    susanoo_ruby::window::install(&WINDOW_STUB);
    // The host's value objects, before the classes get their allocators.
    susanoo_ruby::values::install(&STUB_VALUES);
    /* The engine's order: the value classes (Font's class wraps Color objects
     * while it is defined), then Font's class and allocator, then the methods
     * (`define`, which every class of this crate adds). */
    susanoo_ruby::define_values(ruby).expect("value classes");
    susanoo_ruby::define_font(ruby, &STUB).expect("Font class");
    susanoo_ruby::define_bitmap(ruby, &STUB).expect("Bitmap class");
    susanoo_ruby::define(ruby, &STUB).expect("define");
    bitmap_checks(ruby);

    // The engine answers its own probe, and the classes exist.
    let engine: String = ruby.eval("Susanoo.engine").expect("eval");
    assert_eq!(engine, "rust");
    for class in ["Color", "Tone", "Rect", "Table"] {
        let defined: bool = ruby
            .eval(&format!("Object.const_defined?(:{class})"))
            .expect("eval");
        assert!(defined, "{class} is defined");
    }

    // The engine's exception classes, which `define` makes (`RbData`'s table
    // used to): the names and the hierarchy the C++ defined, with the reset
    // class the RGSS version names — this VM is RGSS3, so `RGSSReset`, not
    // `Reset` (the wave-8 test is the RGSS1 one).
    let ancestors: String = ruby
        .eval("MKXPError.ancestors.first(2).map(&:to_s).join('/')")
        .expect("MKXPError");
    assert_eq!(ancestors, "MKXPError/Exception");
    for (class, superclass) in [
        ("RGSSError", "StandardError"),
        ("RGSSReset", "Exception"),
        ("SDLError", "Exception"),
        ("PHYSFSError", "Exception"),
        ("Errno::ENOENT", "SystemCallError"),
    ] {
        let parent: String = ruby
            .eval(&format!("{class}.superclass.to_s"))
            .expect("superclass");
        assert_eq!(parent, superclass, "{class}");
    }
    let reset1: bool = ruby.eval("Object.const_defined?(:Reset)").expect("eval");
    assert!(!reset1, "RGSS3 names it RGSSReset");

    // Every method is arity -1, as the C++ defines it (so arguments are scanned
    // by the method, not refused by the VM).
    let arities: Vec<i64> = ruby
        .eval(
            "[Color.instance_method(:red).arity, Color.instance_method(:red=).arity, \
             Tone.instance_method(:gray=).arity, Rect.instance_method(:x).arity, \
             Rect.instance_method(:empty).arity, Table.instance_method(:[]).arity, \
             Table.instance_method(:resize).arity, Color.instance_method(:to_s).arity]",
        )
        .expect("arities");
    assert_eq!(arities, vec![-1; 8]);

    // Argument counts and types, in the C++ order (rb_get_args).
    assert_eq!(
        raised(ruby, "Color.new(1, 2)"),
        "ArgumentError: wrong number of arguments"
    );
    assert_eq!(
        raised(ruby, "Color.new(\"a\", 1, 2)"),
        "TypeError: Argument 0: Expected float"
    );
    assert_eq!(
        raised(ruby, "Color.new(1, 2, 3, nil)"),
        "TypeError: Argument 3: Expected float"
    );
    assert_eq!(
        raised(ruby, "Tone.new(1, 2)"),
        "ArgumentError: wrong number of arguments"
    );
    assert_eq!(
        raised(ruby, "Rect.new(1, 2, 3)"),
        "ArgumentError: wrong number of arguments"
    );
    assert_eq!(
        raised(ruby, "Rect.new(1, 2, 3, \"4\")"),
        "TypeError: Argument 3: Expected fixnum"
    );
    assert_eq!(raised(ruby, "Rect.new(1, 2, 3, 4.5)"), "ok");

    // A disposed (here: never given an object by the stub) object: its methods
    // raise the RGSS error with the class name, and disposal is checked before
    // the arguments.
    assert_eq!(
        raised(ruby, "Color.allocate.red"),
        "RGSSError: disposed color"
    );
    assert_eq!(
        raised(ruby, "Color.allocate.red = \"x\""),
        "RGSSError: disposed color"
    );
    assert_eq!(raised(ruby, "Rect.allocate.x"), "RGSSError: disposed rect");
    assert_eq!(
        raised(ruby, "Color.allocate == 1"),
        "RGSSError: disposed color"
    );
    assert_eq!(
        raised(ruby, "Tone.allocate.to_s"),
        "RGSSError: disposed tone"
    );

    // An object that went through `initialize` holds the host's object: the
    // allocator's default is replaced by the one `make` returned.
    assert_eq!(raised(ruby, "Color.new(0, 0, 0).red"), "ok");
    assert_eq!(raised(ruby, "Rect.new(1, 2, 3, 4).x"), "ok");
    // `initialize_copy` makes a copy through the host (`values::copy`) and
    // gives it to the duplicate.
    assert_eq!(raised(ruby, "Color.new(0, 0, 0).dup.red"), "ok");
    assert_eq!(raised(ruby, "Table.new(2, 2).dup.xsize"), "ok");
    assert_eq!(raised(ruby, "Tone.new(1, 2, 3, 4).dup.to_s"), "ok");
    // A receiver that already holds an object (here, one made by `initialize`;
    // in the engine, a Sprite's `src_rect` or a Tilemap's `map_data`) copies
    // the values into it, so the address a scene element points at survives:
    // `assign` runs, and no new object is made for the receiver.
    let before = {
        let seen = SEEN.lock().unwrap();
        (seen.assignments, seen.copies)
    };
    assert_eq!(
        raised(
            ruby,
            "c = Color.new(0, 0, 0); c.send(:initialize_copy, Color.new(1, 2, 3, 4)); c.red"
        ),
        "ok"
    );
    let after = {
        let seen = SEEN.lock().unwrap();
        (seen.assignments, seen.copies)
    };
    assert_eq!(after.0, before.0 + 1, "the copy goes into the receiver");
    assert_eq!(after.1, before.1, "the receiver keeps its object");
    // A frozen value object is refused before anything is replaced, and the
    // message Ruby builds for it inspects the receiver through a zero-argument
    // C call (`rb_inspect`): that path must not abort (see the macro in
    // `etc.rs`).
    let frozen_copy: Vec<String> = ruby
        .eval(
            "begin\n\
               r = Rect.new(1, 2, 3, 4).freeze\n\
               r.send(:initialize_copy, Rect.new(5, 6, 7, 8))\n\
               ['no raise']\n\
             rescue Exception => e\n\
               [e.class.name, e.message.include?('frozen') ? 'frozen' : 'other']\n\
             end",
        )
        .expect("frozen initialize_copy");
    assert_eq!(frozen_copy, vec!["FrozenError", "frozen"]);
    // A duplicate of an object with no engine object is disposed, as the C++
    // `getPrivateData` on the original was.
    assert_eq!(
        raised(ruby, "Tone.allocate.dup"),
        "RGSSError: disposed tone"
    );

    // Table: one to three sizes, the message gives the range.
    assert_eq!(
        raised(ruby, "Table.new"),
        "ArgumentError: wrong number of arguments (given 0, expected 1..3)"
    );
    assert_eq!(
        raised(ruby, "Table.new(1, 2, 3, 4)"),
        "ArgumentError: wrong number of arguments (given 4, expected 1..3)"
    );
    assert_eq!(raised(ruby, "Table.new(1)"), "ok");
    assert_eq!(ruby.eval::<i64>("Table.new(1, 2, 3).xsize").unwrap(), 1);

    // `Table#[]` reads its indices with NUM2INT: a Float truncates and an object with `to_int` is asked, exactly as
    // before the immediate-integer shortcut (a plain Fixnum must not skip the coercion of anything else).
    assert_eq!(
        raised(
            ruby,
            "t = Table.new(4, 4); t[2, 1] = 9; \
             o = Object.new; def o.to_int; 2; end; \
             raise 'float' unless t[2.9, 1.9] == t[2, 1]; \
             raise 'to_int' unless t[o, 1] == t[2, 1]"
        ),
        "ok"
    );
    assert_eq!(
        raised(ruby, "Table.new(2, 2)[Object.new, 0]"),
        "TypeError: no implicit conversion of Object into Integer"
    );

    // Marshal: the argument, then the form.
    assert_eq!(
        raised(ruby, "Color._load(1)"),
        "TypeError: Argument 0: Expected string"
    );
    assert_eq!(
        raised(ruby, "Color._load(\"abc\")"),
        "ArgumentError: Color: Serialized data invalid"
    );
    assert_eq!(
        raised(ruby, "Table._load(\"abc\")"),
        "RGSSError: Marshal: Table: bad file format"
    );

    // Extra arguments are accepted and ignored, as the measured C++ build did
    // (tests/rbsurface/baseline.txt): the object is made from the first ones.
    assert_eq!(raised(ruby, "Color.new(1, 2, 3, 4, 5).class.to_s"), "ok");
    assert_eq!(raised(ruby, "Tone.new(1, 2, 3, 4, 5)"), "ok");
    assert_eq!(raised(ruby, "Rect.new(1, 2, 3, 4, 5)"), "ok");

    // Rect's ints are truncated toward zero, as NUM2LONG does (the surface
    // baseline has Rect.new(1.9,2.9,3.9,4.9) reading back 1,2,3,4).
    assert_eq!(raised(ruby, "Rect.new(1.9, 2.9, 3.9, 4.9)"), "ok");
    assert_eq!(SEEN.lock().unwrap().made, vec![1.0, 2.0, 3.0, 4.0]);
    assert_eq!(raised(ruby, "Rect.new(-1.9, 2, 3, 4)"), "ok");
    assert_eq!(SEEN.lock().unwrap().made, vec![-1.0, 2.0, 3.0, 4.0]);

    // Table: indices outside the table read as nil; negatives too; writes are
    // never refused. The stub table is 2 x 2 x 1, filled with 7.
    assert_eq!(raised(ruby, "t = Table.new(2, 2); t[1, 1].nil?"), "ok");
    assert_eq!(ruby.eval::<i64>("t = Table.new(2, 2); t[1, 1]").unwrap(), 7);
    assert!(
        ruby.eval::<bool>("t = Table.new(2, 2); t[-1, 0].nil?")
            .unwrap()
    );
    assert!(
        ruby.eval::<bool>("t = Table.new(2, 2); t[0, -1].nil?")
            .unwrap()
    );
    assert!(
        ruby.eval::<bool>("t = Table.new(2, 2); t[2, 0].nil?")
            .unwrap()
    );
    assert!(
        ruby.eval::<bool>("t = Table.new(2, 2); t[0, 0, 1].nil?")
            .unwrap()
    );
    assert_eq!(ruby.eval::<i64>("Table.new(2, 2, 3).zsize").unwrap(), 3);
    assert_eq!(ruby.eval::<i64>("Table.new(-4, 2).xsize").unwrap(), 0);

    // Disposal comes before the argument: set on a disposed Rect raises it.
    assert_eq!(
        raised(ruby, "Rect.allocate.set(\"x\")"),
        "RGSSError: disposed rect"
    );

    /* Font and Graphics: the surface the C++ bindings defined, and the argument
     * rules they had. The stubs hold no object, so every getter that reaches
     * one reads as disposed — the C++ order of checks shows through that. */

    // The methods exist with the C++ arity, and Graphics keeps them private on
    // the instance side (`rb_define_module_function`).
    let font_methods: Vec<String> = ruby
        .eval("Font.instance_methods(false).map(&:to_s).sort")
        .expect("font methods");
    // `initialize` and `initialize_copy` are private, as Ruby keeps them (the
    // C++ defined them the same way), and the stub reports RGSS3, so the
    // RGSS3 attributes are there too.
    assert_eq!(
        font_methods,
        vec![
            "bold",
            "bold=",
            "color",
            "color=",
            "italic",
            "italic=",
            "name",
            "name=",
            "out_color",
            "out_color=",
            "outline",
            "outline=",
            "shadow",
            "shadow=",
            "size",
            "size="
        ]
    );
    let font_singletons: Vec<String> = ruby
        .eval("Font.singleton_methods(false).map(&:to_s).sort")
        .expect("font singletons");
    assert_eq!(
        font_singletons,
        vec![
            "default_bold",
            "default_bold=",
            "default_color",
            "default_color=",
            "default_italic",
            "default_italic=",
            "default_name",
            "default_name=",
            "default_out_color",
            "default_out_color=",
            "default_outline",
            "default_outline=",
            "default_shadow",
            "default_shadow=",
            "default_size",
            "default_size=",
            "exist?"
        ]
    );
    let font_arities: Vec<i64> = ruby
        .eval(
            "[Font.instance_method(:size).arity, Font.instance_method(:name=).arity, \
             Font.singleton_method(:exist?).arity, Font.singleton_method(:default_name=).arity, \
             Graphics.method(:update).arity, Graphics.method(:transition).arity]",
        )
        .expect("arities");
    assert_eq!(font_arities, vec![-1; 6]);
    let graphics_private: bool = ruby
        .eval("Graphics.private_instance_methods(false).include?(:delta)")
        .expect("module function");
    assert!(
        graphics_private,
        "a module function is also a private method"
    );

    // A font made by hand holds no engine object, and every attribute reads as
    // disposed then — but `size=` checks its count before the object while
    // `name=` checks the object first, which is the C++ order.
    assert_eq!(
        raised(ruby, "Font.allocate.size"),
        "RGSSError: disposed font"
    );
    assert_eq!(
        raised(ruby, "Font.allocate.send(:size=, 1, 2)"),
        "ArgumentError: wrong number of arguments (2 for 1)"
    );
    assert_eq!(
        raised(ruby, "Font.allocate.send(:name=, \"a\", \"b\")"),
        "RGSSError: disposed font"
    );
    assert_eq!(
        raised(ruby, "Font.allocate.color = 1"),
        "RGSSError: disposed font"
    );

    // A font Font.new made reads and writes through the engine, and the
    // argument coercions are the C++ ones.
    assert_eq!(raised(ruby, "Font.new.size"), "ok");
    assert_eq!(
        raised(ruby, "Font.new.size = \"x\""),
        "TypeError: Argument 0: Expected fixnum"
    );
    assert_eq!(
        raised(ruby, "Font.new.bold = 1"),
        "TypeError: Argument 0: Expected bool"
    );
    assert_eq!(
        raised(ruby, "Font.new.size = 1, 2"),
        "TypeError: Argument 0: Expected fixnum"
    );
    assert_eq!(raised(ruby, "Font.new(\"Arial\", 24)"), "ok");
    assert_eq!(
        raised(ruby, "Font.new(\"Arial\", \"24\")"),
        "TypeError: Argument 1: Expected fixnum"
    );
    // The values a font reads back: the name is the object it was made with, the
    // attributes go through the engine, and the colour is a Color object (the
    // wrapping is the host's now, so the stub's colour is wrapped too).
    let font_state: String = ruby
        .eval(
            "f = Font.new(\"Arial\", 24); f.bold = true; \
             [f.name, f.size, f.bold, f.italic, f.color.class, f.dup.name, f.dup.size].inspect",
        )
        .expect("font state");
    assert_eq!(
        font_state,
        "[\"Arial\", 24, true, false, Color, \"Arial\", 24]"
    );

    // `initialize_copy` copies the font but sets no name ivar, as the C++ did:
    // a duplicate keeps the name only because Ruby's `dup` copied the ivars,
    // and an object given the copy directly has none.
    let copied: String = ruby
        .eval(
            "f = Font.new(\"Arial\", 24); f2 = Font.allocate; \
             f2.send(:initialize_copy, f); [f2.name, f2.size].inspect",
        )
        .expect("initialize_copy");
    assert_eq!(copied, "[nil, 24]");

    // Re-initialising assigns into the font the object already holds.
    let reinitialised: String = ruby
        .eval(
            "f = Font.new(\"Arial\", 24); f.send(:initialize, \"Times\", 12); \
             [f.name, f.size].inspect",
        )
        .expect("reinitialise");
    assert_eq!(reinitialised, "[\"Times\", 12]");

    /* The colors are the host's objects and each font has its own: #color is a
     * Color object, `color=` copies the argument's channels but keeps the
     * original ivar (`DEF_PROP_OBJ_VAL`), whose allocation the font reads, a
     * duplicate wraps its own clone, and the class-level colour is another
     * object again. */
    let colors: String = ruby
        .eval(
            "f = Font.new; c = f.color; f.color = Color.new(1, 2, 3, 4); \
             g = f.dup; \
             [f.color.is_a?(Color) && c.is_a?(Color), c.equal?(f.color), \
              f.color.equal?(g.color), Font.default_color.equal?(c)].inspect",
        )
        .expect("colors");
    assert_eq!(colors, "[true, true, false, false]");
    let retained: String = ruby
        .eval(
            "f = Font.new; original = f.color; f.color = Color.new(7, 8, 9, 10); \
             replacement = f.color; GC.start; [original.equal?(f.color), original.equal?(replacement), replacement.red].inspect",
        )
        .expect("retained color wrapper");
    assert_eq!(retained, "[true, true, 0.0]");

    // No names means the class's default_name, which is an ivar the C++
    // initialisation sets.
    let default_name: String = ruby
        .eval("Font.default_name = \"Times\"; Font.new.name")
        .expect("default name");
    assert_eq!(default_name, "Times");

    assert_eq!(
        raised(ruby, "Font.exist?()"),
        "ArgumentError: wrong number of arguments"
    );
    assert_eq!(
        raised(ruby, "Font.exist?(\"Ari\\u0000al\")"),
        "ArgumentError: string contains null byte"
    );
    let exists: bool = ruby.eval("Font.exist?(\"Arial\")").expect("exist?");
    assert!(!exists);
    let exists: bool = ruby.eval("Font.exist?(5)").expect("exist?");
    assert!(!exists);

    // The class setters return the value they coerced, the instance setters the
    // argument they were given.
    let default_size: i64 = ruby
        .eval("Font.default_size = 24.9")
        .expect("default_size=");
    assert_eq!(default_size, 24);
    let default_bold: bool = ruby.eval("Font.default_bold = nil").expect("default_bold=");
    assert!(!default_bold);
    let default_name: String = ruby.eval("Font.default_name = \"Arial\"").expect("name=");
    assert_eq!(default_name, "Arial");
    let default_color: String = ruby
        .eval("Font.default_color.is_a?(Color).to_s")
        .expect("default_color");
    assert_eq!(
        default_color, "true",
        "the class ivar wraps the host's Color"
    );
    // The stub engine is RGSS3, so the class wraps its out colour too.
    let default_out_color: String = ruby
        .eval("Font.default_out_color.is_a?(Color).to_s")
        .expect("default_out_color");
    assert_eq!(
        default_out_color, "true",
        "the class ivar wraps the host's out colour"
    );

    // Graphics: the counts and conversions the C++ had.
    assert_eq!(
        raised(ruby, "Graphics.play_movie()"),
        "ArgumentError: wrong number of arguments (given 0, expected 1..3)"
    );
    assert_eq!(
        raised(ruby, "Graphics.play_movie(1)"),
        "TypeError: no implicit conversion of Integer into String"
    );
    assert_eq!(
        raised(ruby, "Graphics.play_movie(\"a.mpg\", 1, 2, 3)"),
        "ArgumentError: wrong number of arguments (given 4, expected 1..3)"
    );
    assert_eq!(
        raised(ruby, "Graphics.play_movie(\"a.mpg\", \"loud\")"),
        "TypeError: no implicit conversion of String into Integer"
    );
    assert_eq!(
        raised(ruby, "Graphics.play_movie(\"a.mpg\", 10, 5)"),
        "TypeError: Argument 0: Expected bool"
    );
    assert_eq!(
        raised(ruby, "Graphics.screenshot()"),
        "ArgumentError: wrong number of arguments (given 0, expected 1)"
    );
    assert_eq!(
        raised(ruby, "Graphics.screenshot(1)"),
        "TypeError: no implicit conversion of Integer into String"
    );
    assert_eq!(
        raised(ruby, "Graphics.transition(\"x\")"),
        "TypeError: Argument 0: Expected fixnum"
    );
    assert_eq!(
        raised(ruby, "Graphics.transition(8, 1)"),
        "TypeError: Argument 1: Expected string"
    );
    assert_eq!(
        raised(ruby, "Graphics.transition(8, \"a.png\", nil)"),
        "TypeError: Argument 2: Expected fixnum"
    );
    assert_eq!(
        raised(ruby, "Graphics.wait()"),
        "ArgumentError: wrong number of arguments"
    );
    assert_eq!(
        raised(ruby, "Graphics.resize_screen(1)"),
        "ArgumentError: wrong number of arguments"
    );
    assert_eq!(
        raised(ruby, "Graphics.resize_window(1, 2, 3)"),
        "TypeError: Argument 2: Expected bool"
    );
    assert_eq!(raised(ruby, "Graphics.transition"), "ok");
    assert_eq!(raised(ruby, "Graphics.transition(8, \"a.png\", 1)"), "ok");

    // The property setters return what they took, coerced: a fixnum for the
    // integer properties, `rb_bool_arg`'s answer for the boolean ones (nil is
    // false, and anything but true, false and nil is refused), a float for
    // `scale`.
    let frame_rate: i64 = ruby
        .eval("Graphics.frame_rate = 30.9")
        .expect("frame_rate=");
    assert_eq!(frame_rate, 30);
    assert_eq!(
        raised(ruby, "Graphics.frameskip = 1"),
        "TypeError: Argument 0: Expected bool"
    );
    let frameskip: bool = ruby.eval("Graphics.frameskip = nil").expect("frameskip=");
    assert!(!frameskip);
    let scale: f64 = ruby.eval("Graphics.scale = 2").expect("scale=");
    assert_eq!(scale, 2.0);
    let getter: i64 = ruby.eval("Graphics.frame_rate").expect("frame_rate");
    assert_eq!(getter, 40);
    assert_eq!(
        raised(ruby, "Graphics.frame_rate = \"x\""),
        "TypeError: Argument 0: Expected fixnum"
    );
    // The coercion comes first and extra arguments are ignored, as the
    // measured C++ build ignored them.
    assert_eq!(
        raised(ruby, "Graphics.send(:frameskip=, 1, 2)"),
        "TypeError: Argument 0: Expected bool"
    );
    assert_eq!(raised(ruby, "Graphics.send(:frameskip=, true, 2)"), "ok");
    assert_eq!(raised(ruby, "Graphics.update"), "ok");
    assert_eq!(raised(ruby, "Graphics.freeze"), "ok");
    audio_and_input(ruby);
}

/// `Audio` and `Input` in the VM: the module surface (names, arity -1, the
/// singleton and module-function forms), the constants, the argument messages,
/// the return types, and the engine's status turned into the right exception.
fn audio_and_input(ruby: &magnus::Ruby) {
    // Audio: every function is a module function, arity -1.
    let audio_ok: bool = ruby
        .eval(
            "%i[bgm_play bgm_stop bgm_fade bgm_volume bgm_set_volume bgm_pos bgs_play \
                bgs_stop bgs_fade bgs_pos me_play me_stop me_fade se_play se_stop \
                setup_midi __reset__].all? { |m| Audio.respond_to?(m) && \
                Audio.method(m).arity == -1 }",
        )
        .expect("audio");
    assert!(
        audio_ok,
        "every Audio function is a module function of arity -1"
    );

    // Audio returns: nil for play/stop, the numbers for the readers.
    assert_eq!(raised(ruby, "Audio.bgm_play(\"Town\").nil?.to_s"), "ok");
    assert!(
        ruby.eval::<bool>("Audio.bgm_play(\"Town\").nil?")
            .expect("nil")
    );
    assert_eq!(ruby.eval::<i64>("Audio.bgm_volume").expect("volume"), 77);
    assert_eq!(ruby.eval::<f64>("Audio.bgm_pos").expect("pos"), 1.5);
    assert_eq!(ruby.eval::<f64>("Audio.bgs_pos").expect("bgs pos"), 2.25);

    // Audio.bgm_play passes volume, pitch and track to the engine as given; the
    // default volume and pitch are 100, a nil track is every track (-127), and
    // the name reaches the engine unchanged. The clamps (volume 0..100, pitch
    // 50..150) are the host's, in susanoo-app/src/audio.rs, not the binding's.
    assert_eq!(raised(ruby, "Audio.bgm_play(\"Town\")"), "ok");
    assert_eq!(
        raised(ruby, "Audio.bgm_play(\"Town\", 150, 30, 0.0, 2)"),
        "ok"
    );
    {
        let (v, p, t, name) = LAST_BGM.lock().unwrap().clone();
        assert_eq!((v, p, t, name.as_str()), (150, 30, 2, "Town"));
    }
    assert_eq!(raised(ruby, "Audio.bgm_play(\"Field\")"), "ok");
    {
        let (v, p, t, name) = LAST_BGM.lock().unwrap().clone();
        assert_eq!((v, p, t, name.as_str()), (100, 100, -127, "Field"));
    }
    assert_eq!(
        raised(ruby, "Audio.bgm_play(\"Field\", 50.9, 75, 0.0, nil)"),
        "ok"
    );
    {
        let (v, p, t, _) = LAST_BGM.lock().unwrap().clone();
        assert_eq!(
            (v, p, t),
            (50, 75, -127),
            "a Float volume truncates, nil track is every track"
        );
    }

    // Audio argument rules: the name is a String, the track a number.
    assert_eq!(
        raised(ruby, "Audio.bgm_play(1)"),
        "TypeError: Argument 0: Expected string"
    );
    assert_eq!(
        raised(ruby, "Audio.bgm_play"),
        "ArgumentError: wrong number of arguments"
    );
    // Extra arguments are accepted and ignored, as the measured C++ build does.
    assert_eq!(raised(ruby, "Audio.se_play(\"x\", 1, 2, 3)"), "ok");
    assert_eq!(
        raised(ruby, "Audio.bgm_fade(\"x\")"),
        "TypeError: Argument 0: Expected fixnum"
    );

    // A failed Audio call raises the class its status names (1 + RbException:
    // MKXP, so MKXPError, which `susanoo_ruby::exceptions` defines) with the
    // message from error().
    assert_eq!(raised(ruby, "Audio.bgs_stop"), "MKXPError: the stub failed");

    // Input: the surface.
    let input_ok: bool = ruby
        .eval(
            "%i[delta update press? trigger? repeat? release? count time? pressex? \
                triggerex? repeatex? releaseex? repeatcount timeex? dir4 dir8 \
                mouse_x mouse_y scroll_v mouse_in_window mouse_in_window? \
                raw_key_states text_input text_input= gets clipboard clipboard=].all? \
                { |m| Input.respond_to?(m) && Input.method(m).arity == -1 }",
        )
        .expect("input");
    assert!(
        input_ok,
        "every Input function is a module function of arity -1"
    );

    // The Controller submodule and its functions.
    let controller_ok: bool = ruby
        .eval(
            "%i[connected? name power_level axes_left axes_right axes_trigger \
                raw_button_states raw_axes pressex? triggerex? repeatex? releaseex? \
                repeatcount timeex?].all? { |m| Input::Controller.respond_to?(m) }",
        )
        .expect("controller");
    assert!(controller_ok, "Input::Controller has its functions");

    // RGSS3 constants: the Symbol of each name; the hash holds the codes.
    assert_eq!(
        ruby.eval::<String>("Input::DOWN.inspect").expect("down"),
        ":DOWN"
    );

    // press?: a true/false from the host; an Integer button, a Symbol by name.
    assert!(
        ruby.eval::<bool>("Input.press?(Input::DOWN)")
            .expect("press")
    );
    assert!(
        !ruby
            .eval::<bool>("Input.release?(Input::DOWN)")
            .expect("release")
    );
    assert_eq!(
        ruby.eval::<i64>("Input.count(Input::DOWN)").expect("count"),
        7
    );
    assert_eq!(
        ruby.eval::<f64>("Input.time?(Input::DOWN)").expect("time"),
        0.5
    );
    assert_eq!(ruby.eval::<f64>("Input.delta").expect("delta"), 0.125);
    assert_eq!(ruby.eval::<i64>("Input.dir4").expect("dir4"), 6);
    assert_eq!(ruby.eval::<i64>("Input.dir8").expect("dir8"), 6);
    assert!(ruby.eval::<bool>("Input.mouse_in_window?").expect("mouse"));

    // Ex forms: a Symbol is a key name, a number is a virtual key.
    // A Symbol is a key name (isVKey 0); a number is a virtual key (isVKey 1).
    // The stub records what the engine received.
    assert_eq!(ruby.eval::<i64>("Input.repeatcount(:A)").expect("name"), 9);
    // The stub's scancode_of answers 0 for every name, so the name reaches the
    // engine as code 0 with isVKey 0 (the name lookup itself is the engine's).
    assert_eq!(*LAST_KEY.lock().unwrap(), (0, 0));
    assert_eq!(ruby.eval::<i64>("Input.repeatcount(27)").expect("vkey"), 9);
    assert_eq!(*LAST_KEY.lock().unwrap(), (27, 1));

    assert_eq!(
        ruby.eval::<i64>("Input.repeatcount(:A)").expect("keycount"),
        9
    );
    assert_eq!(ruby.eval::<f64>("Input.timeex?(:A)").expect("timeex"), 0.25);

    // The argument count of the Input queries (rb_check_argc).
    assert_eq!(
        raised(ruby, "Input.press?"),
        "ArgumentError: wrong number of arguments (given 0, expected 1)"
    );
    assert_eq!(
        raised(ruby, "Input.press?(1, 2)"),
        "ArgumentError: wrong number of arguments (given 2, expected 1)"
    );

    // Frame arrays: booleans, the axes as Floats over 32767.0.
    assert_eq!(
        ruby.eval::<Vec<bool>>("Input.raw_key_states")
            .expect("keys"),
        vec![true, false, true]
    );
    assert_eq!(
        ruby.eval::<Vec<f64>>("Input::Controller.raw_axes")
            .expect("axes"),
        vec![1.0, -1.0]
    );
    // No controller: axes_left has the two leading zeros, four entries.
    assert_eq!(
        ruby.eval::<usize>("Input::Controller.axes_left.size")
            .expect("axes size"),
        4
    );
    assert_eq!(
        ruby.eval::<String>("Input::Controller.power_level.inspect")
            .expect("power"),
        ":UNKNOWN"
    );
    assert_eq!(
        ruby.eval::<String>("Input::Controller.name").expect("name"),
        ""
    );

    // text_input=: the value the assignment gives is checked by the referee
    // (the C++ returns a C bool through VALUE); here only that it runs.
    assert_eq!(raised(ruby, "Input.text_input = true"), "ok");
    assert_eq!(raised(ruby, "Input.text_input = false"), "ok");
    assert_eq!(ruby.eval::<String>("Input.gets").expect("gets"), "typed");

    // update: the engine's shutdown exception comes back as MKXPError — the
    // status path (class index, message) is what runs.
    assert_eq!(
        raised(ruby, "Input.update"),
        "MKXPError: the host has no clipboard"
    );

    // Clipboard: the host has none, so both raise RuntimeError (status 1 + 10).
    assert_eq!(
        raised(ruby, "Input.clipboard"),
        "RuntimeError: the host has no clipboard"
    );
    assert_eq!(
        raised(ruby, "Input.clipboard = \"x\""),
        "RuntimeError: the host has no clipboard"
    );
    assert_eq!(
        raised(ruby, "Input.clipboard = 1"),
        "TypeError: no implicit conversion of Integer into String"
    );
    // --- the scene elements (waves 5 and 6) ---------------------------------
    // RGSS3's Window makes its contents with Bitmap.new(1, 1); the Bitmap
    // class is the engine's, so a stub stands in for it here.
    let _: Value = ruby
        .eval("class Bitmap; def initialize(w, h); end; end; nil")
        .expect("a stub Bitmap for Window#contents");

    // A scene element is made by the host (its `initialize` asks the host for
    // its `src_rect`, colour and tone), so the stub answers the class defaults
    // from here on. Everything a value class's own assertions above pinned with
    // a refusal is behind us.
    MAKE_DEFAULTS.store(true, Ordering::SeqCst);

    // Sprite defines exactly the C++ binding's methods.
    let sprite: Vec<String> = ruby
        .eval("Sprite.instance_methods(false).map(&:to_s).sort")
        .expect("Sprite methods");
    let expected: Vec<String> = SPRITE_METHODS.iter().map(|m| m.to_string()).collect();
    assert_eq!(sprite, expected, "Sprite's method set is the C++ one");

    // `initialize` stays private, the allocator makes an instance.
    let private: bool = ruby
        .eval("Sprite.private_instance_methods(false).include?(:initialize)")
        .expect("Sprite#initialize is private");
    assert!(private);
    let allocated: String = ruby
        .eval("Sprite.allocate.class.name")
        .expect("Sprite.allocate");
    assert_eq!(allocated, "Sprite");

    // The constructor takes nil or a Viewport, as the C++ did.
    assert_eq!(
        raised(ruby, "Sprite.new(1)"),
        "TypeError: Can't convert Integer into Viewport"
    );
    assert_eq!(raised(ruby, "Sprite.new(nil)"), "ok");
    assert_eq!(raised(ruby, "Sprite.new(nil).dispose"), "ok");
    assert_eq!(raised(ruby, "Sprite.new(nil).disposed?"), "ok");
    assert_eq!(
        raised(ruby, "Sprite.new(nil).flash"),
        "ArgumentError: wrong number of arguments"
    );
    assert_eq!(
        raised(ruby, "Sprite.new(nil).flash(nil, \"x\")"),
        "TypeError: Argument 1: Expected fixnum"
    );

    // The property setters: one argument first (the C++ rb_check_argc
    // message), then the coercion.
    assert_eq!(
        raised(ruby, "Sprite.new(nil).send(:opacity=, 1, 2)"),
        "ArgumentError: wrong number of arguments (2 for 1)"
    );
    assert_eq!(
        raised(ruby, "Sprite.new(nil).opacity = \"x\""),
        "TypeError: Argument 0: Expected fixnum"
    );
    assert_eq!(
        raised(ruby, "Sprite.new(nil).send(:zoom_x=, 1, 2)"),
        "ArgumentError: wrong number of arguments (2 for 1)"
    );
    assert_eq!(
        raised(ruby, "Sprite.new(nil).mirror = 1"),
        "TypeError: Argument 0: Expected bool"
    );
    assert_eq!(
        raised(ruby, "Sprite.new(nil).bitmap = 1"),
        "TypeError: Can't convert Integer into Bitmap"
    );
    assert_eq!(
        raised(ruby, "Sprite.new(nil).src_rect = 1"),
        "TypeError: Can't convert Integer into Rect"
    );
    assert_eq!(
        raised(ruby, "Sprite.new(nil).viewport = 1"),
        "TypeError: Can't convert Integer into Viewport"
    );

    // A property setter returns its argument as given; the scene element's
    // z= and visible= return the coerced value (rb_fix_new / rb_bool_new).
    let opacity: f64 = ruby
        .eval("Sprite.new(nil).opacity = 2.9")
        .expect("opacity=");
    assert_eq!(opacity, 2.9);
    let z: i64 = ruby.eval("Sprite.new(nil).z = 2.9").expect("z=");
    assert_eq!(z, 2);
    let visible: bool = ruby
        .eval("Sprite.new(nil).visible = nil")
        .expect("visible=");
    assert!(!visible);
    let rect: String = ruby
        .eval("Sprite.new(nil).src_rect.class.name")
        .expect("src_rect");
    assert_eq!(rect, "Rect");

    // A frozen receiver is refused before the engine is changed. The setters
    // and `initialize` write the instance variable after the engine call, and
    // the wrapper then made for a property object would be garbage, freeing an
    // object the element still points at.
    let frozen_setter: Vec<String> = ruby
        .eval(
            "begin\n\
               s = Sprite.new(nil)\n\
               s.freeze\n\
               s.viewport = nil\n\
               ['no raise']\n\
             rescue Exception => e\n\
               [e.class.name, e.message.include?('frozen') ? 'frozen' : 'other']\n\
             end",
        )
        .expect("frozen setter");
    assert_eq!(frozen_setter, vec!["FrozenError", "frozen"]);
    let frozen_initialize: Vec<String> = ruby
        .eval(
            "begin\n\
               Sprite.allocate.freeze.send(:initialize)\n\
               ['no raise']\n\
             rescue Exception => e\n\
               [e.class.name, e.message.include?('frozen') ? 'frozen' : 'other']\n\
             end",
        )
        .expect("frozen initialize");
    assert_eq!(frozen_initialize, vec!["FrozenError", "frozen"]);

    // Viewport: none, one Rect, or four ints; RGSS3 has the no-argument form.
    assert_eq!(raised(ruby, "Viewport.new"), "ok");
    assert_eq!(
        raised(ruby, "Viewport.new(1)"),
        "TypeError: Can't convert Integer into Rect"
    );
    assert_eq!(
        raised(ruby, "Viewport.new(1, 2, 3)"),
        "ArgumentError: wrong number of arguments"
    );

    // Window (RGSS3): only exactly four arguments are read; any other count
    // leaves x, y, width and height zero and raises nothing.
    assert_eq!(raised(ruby, "Window.new"), "ok");
    assert_eq!(raised(ruby, "Window.new(1, 2, 3)"), "ok");
    assert_eq!(raised(ruby, "Window.new(1, 2, 3, 4, 5)"), "ok");
    assert_eq!(
        raised(ruby, "Window.new(1, 2, 3, 4).move(1, 2, 3)"),
        "ArgumentError: wrong number of arguments"
    );
    assert_eq!(
        raised(ruby, "Window.new(1, 2, 3, 4, 5).move(1, 2, 3, 4)"),
        "ok"
    );
    assert_eq!(raised(ruby, "Window.new.open?"), "ok");
    assert_eq!(raised(ruby, "Window.new.tone"), "ok");
    let contents: String = ruby
        .eval("Window.new.contents.class.name")
        .expect("contents");
    assert_eq!(contents, "Bitmap");
    let window: Vec<String> = ruby
        .eval("Window.instance_methods(false).map(&:to_s).sort")
        .expect("Window methods");
    for name in [
        "move",
        "open?",
        "close?",
        "arrows_visible",
        "padding",
        "padding_bottom",
        "tone",
    ] {
        assert!(window.iter().any(|m| m == name), "Window has {name}");
    }
    assert!(!window.iter().any(|m| m == "stretch"));

    // Tilemap (RGSS3): its BitmapArray view, `flags` rather than `passages`.
    assert_eq!(
        raised(ruby, "Tilemap.new(1)"),
        "TypeError: Can't convert Integer into Viewport"
    );
    assert_eq!(raised(ruby, "Tilemap.new"), "ok");
    let array: String = ruby
        .eval("Tilemap.new.bitmaps.class.name")
        .expect("bitmaps");
    assert_eq!(array, "Tilemap::BitmapArray");
    assert_eq!(
        raised(ruby, "Tilemap.new.bitmaps[0] = 1"),
        "TypeError: Can't convert Integer into Bitmap"
    );
    let entry: String = ruby
        .eval("Tilemap.new.bitmaps[0].inspect")
        .expect("bitmaps[0]");
    assert_eq!(entry, "nil");
    let out_of_range: Vec<String> = ruby
        .eval("[Tilemap.new.bitmaps[-1].inspect, Tilemap.new.bitmaps[9].inspect]")
        .expect("out of range");
    assert_eq!(out_of_range, vec!["nil", "nil"]);
    let tilemap: Vec<String> = ruby
        .eval("Tilemap.instance_methods(false).map(&:to_s).sort")
        .expect("Tilemap methods");
    assert!(tilemap.iter().any(|m| m == "flags"));
    assert!(!tilemap.iter().any(|m| m == "passages"));
    assert!(tilemap.iter().any(|m| m == "bitmaps"));
    let nested: bool = ruby
        .eval("Tilemap.const_defined?(:BitmapArray, false)")
        .expect("Tilemap::BitmapArray");
    assert!(nested);

    // The attributes reach the host record through the class's *own* typed
    // data: RGSS2/3's Tilemap is not RGSS1's (the two classes have a type
    // each), so a wrong type would answer `disposed tilemap` here.
    assert_eq!(raised(ruby, "t = Tilemap.new; t.ox = 3"), "ok");
    assert_eq!(raised(ruby, "t = Tilemap.new; t.ox = 3; t.ox"), "ok");
    assert_eq!(raised(ruby, "t = Tilemap.new; t.oy = 4; t.oy"), "ok");
    assert_eq!(raised(ruby, "Tilemap.new.visible = false"), "ok");
    assert_eq!(raised(ruby, "Tilemap.new.visible"), "ok");
    assert_eq!(raised(ruby, "Tilemap.new.map_data = Table.new(2, 2)"), "ok");
    assert_eq!(
        raised(ruby, "Tilemap.new.flash_data = Table.new(2, 2)"),
        "ok"
    );
    assert_eq!(raised(ruby, "Tilemap.new.flags = Table.new(2, 2)"), "ok");
    assert_eq!(raised(ruby, "Tilemap.new.update"), "ok");
    assert_eq!(raised(ruby, "Tilemap.new.disposed?"), "ok");
    assert_eq!(raised(ruby, "Tilemap.new.dispose"), "ok");
    // The view takes a Bitmap (with no handle that is nil, as the C++ rule
    // had it) and answers the same object it stored.
    assert_eq!(
        raised(ruby, "Tilemap.new.bitmaps[0] = Bitmap.allocate"),
        "ok"
    );
    assert_eq!(
        raised(ruby, "Tilemap.new.map_data = 1"),
        "TypeError: Can't convert Integer into Table"
    );
}

// --- the scene elements (waves 5 and 6) --------------------------------------

/// The scene elements' engine calls, as `STUB` above: the objects are not here.
/// `data_of` answers with a pointer that is never dereferenced, so a method
/// reaches its getter; `alloc` reveals a plain object as an instance of the
/// class, which is enough to call a method through Ruby.
mod scene_stub {
    use std::ffi::{c_int, c_void};

    fn dummy() -> *mut c_void {
        std::ptr::dangling_mut::<c_void>()
    }

    pub unsafe extern "C" fn screen_scene() -> *mut c_void {
        dummy()
    }
    pub unsafe extern "C" fn viewport_scene(_viewport: *const c_void) -> *mut c_void {
        dummy()
    }
    pub unsafe extern "C" fn dispose_hosted(
        _object: *mut c_void,
        failure: *mut susanoo_ruby::engine_module::RubyFailure,
    ) -> c_int {
        if !failure.is_null() {
            unsafe { (*failure).class_index = -1 };
            unsafe { (*failure).message = std::ptr::null_mut() };
        }
        0
    }
}

/// The tilemaps' host calls (`susanoo_ruby::tilemap::TilemapObjects`): both
/// Tilemap classes reach their object through this trait. The stub answers the
/// stand-in address nothing dereferences, reports nothing as disposed and reads
/// zero for every attribute.
mod tilemap_stub {
    use std::ffi::c_void;

    fn dummy() -> *mut c_void {
        std::ptr::dangling_mut::<c_void>()
    }

    pub struct Stub;

    impl susanoo_ruby::tilemap::TilemapObjects for Stub {
        fn create(
            &self,
            _kind: susanoo_ruby::scene::Kind,
            _scene: *mut c_void,
            _join_child: bool,
        ) -> *mut c_void {
            dummy()
        }
        fn destroy(&self, _tilemap: *mut c_void) {}
        fn disposed(&self, tilemap: *const c_void) -> bool {
            tilemap.is_null()
        }
        fn set(&self, _tilemap: *mut c_void, _property: i32, _value: f64) {}
        fn get(&self, _tilemap: *const c_void, _property: i32) -> f64 {
            0.0
        }
        fn reference(&self, _tilemap: *const c_void, _which: i32) -> *mut c_void {
            dummy()
        }
        fn set_reference(&self, _tilemap: *mut c_void, _which: i32, _value: *mut c_void) {}
        fn set_value(&self, _tilemap: *mut c_void, _which: i32, _value: *mut c_void) {}
        fn set_viewport(&self, _tilemap: *mut c_void, _scene: *mut c_void, _join_child: bool) {}
        fn update(&self, _tilemap: *mut c_void) {}
        fn set_bitmap_at(
            &self,
            _tilemap: *mut c_void,
            _view: susanoo_ruby::scene::Kind,
            _index: i32,
            _bitmap: *mut c_void,
        ) {
        }
    }
}

/// The tilemaps' host, installed with the sprite's, the windows' and the
/// scene's.
static TILEMAP_STUB: tilemap_stub::Stub = tilemap_stub::Stub;

/// The sprite's host calls (`susanoo_ruby::sprite::SpriteObjects`): a Sprite's
/// object is the host's now, so the class reaches it through this trait. The
/// stub answers the stand-in address nothing dereferences, reports nothing as
/// disposed and an empty source rectangle.
mod sprite_stub {
    use std::ffi::c_void;

    fn dummy() -> *mut c_void {
        std::ptr::dangling_mut::<c_void>()
    }

    pub struct Stub;

    impl susanoo_ruby::sprite::SpriteObjects for Stub {
        fn create(&self, _scene: *mut c_void, _join_child: bool) -> *mut c_void {
            dummy()
        }
        fn destroy(&self, _sprite: *mut c_void) {}
        fn disposed(&self, sprite: *const c_void) -> bool {
            sprite.is_null()
        }
        fn set(&self, _sprite: *mut c_void, _property: i32, _value: f64) {}
        fn get(&self, _sprite: *const c_void, _property: i32) -> f64 {
            0.0
        }
        fn set_bitmap(&self, _sprite: *mut c_void, _bitmap: *mut c_void) {}
        fn reference(&self, _sprite: *const c_void, _which: i32) -> *mut c_void {
            dummy()
        }
        fn set_reference(&self, _sprite: *mut c_void, _which: i32, _value: *mut c_void) {}
        fn set_value(&self, _sprite: *mut c_void, _which: i32, _value: *mut c_void) {}
        fn set_viewport(&self, _sprite: *mut c_void, _scene: *mut c_void, _join_child: bool) {}
        fn update(&self, _sprite: *mut c_void) {}
        fn flash(&self, _sprite: *mut c_void, _color: *mut c_void, _duration: i32) {}
        fn size(&self, _sprite: *const c_void) -> [i32; 2] {
            [0, 0]
        }
    }
}

/// The sprite's host, installed with the scene's table.
static SPRITE_STUB: sprite_stub::Stub = sprite_stub::Stub;

/// The viewport's host calls (`susanoo_ruby::viewport::ViewportObjects`): the
/// class is Rust's outright now, so the stub answers the stand-in record
/// nothing dereferences, reports nothing as disposed, and reads a zero
/// rectangle.
mod viewport_stub {
    use std::ffi::c_void;

    fn dummy() -> *mut c_void {
        std::ptr::dangling_mut::<c_void>()
    }

    pub struct Stub;

    impl susanoo_ruby::viewport::ViewportObjects for Stub {
        fn create(&self, _scene: *mut c_void, _rect: Option<[i32; 4]>) -> *mut c_void {
            dummy()
        }
        fn destroy(&self, _viewport: *mut c_void) {}
        fn disposed(&self, viewport: *const c_void) -> bool {
            viewport.is_null()
        }
        fn rect(&self, _viewport: *const c_void) -> [i32; 4] {
            [0, 0, 0, 0]
        }
        fn set(&self, _viewport: *mut c_void, _property: i32, _value: f64) {}
        fn get(&self, _viewport: *const c_void, _property: i32) -> f64 {
            0.0
        }
        fn reference(&self, _viewport: *const c_void, _which: i32) -> *mut c_void {
            dummy()
        }
        fn set_reference(&self, _viewport: *mut c_void, _which: i32, _value: *mut c_void) {}
        fn set_value(&self, _viewport: *mut c_void, _which: i32, _value: *mut c_void) {}
        fn update(&self, _viewport: *mut c_void) {}
        fn flash(&self, _viewport: *mut c_void, _color: *mut c_void, _duration: i32) {}
    }
}

/// The viewport's host, installed with the sprite's, the windows' and the
/// scene's.
static VIEWPORT_STUB: viewport_stub::Stub = viewport_stub::Stub;

/// The windows' host calls (`susanoo_ruby::window::WindowObjects`): both
/// Window classes reach their object through this trait, so the stub answers
/// the stand-in address nothing dereferences, reports nothing as disposed and
/// reads zero for every attribute.
mod window_stub {
    use std::ffi::c_void;

    fn dummy() -> *mut c_void {
        std::ptr::dangling_mut::<c_void>()
    }

    pub struct Stub;

    impl susanoo_ruby::window::WindowObjects for Stub {
        fn create(
            &self,
            _kind: susanoo_ruby::scene::Kind,
            _scene: *mut c_void,
            _join_child: bool,
            _box: Option<[i32; 4]>,
        ) -> *mut c_void {
            dummy()
        }
        fn destroy(&self, _window: *mut c_void) {}
        fn disposed(&self, window: *const c_void) -> bool {
            window.is_null()
        }
        fn set(&self, _window: *mut c_void, _property: i32, _value: f64) {}
        fn get(&self, _window: *const c_void, _property: i32) -> f64 {
            0.0
        }
        fn set_bitmap(&self, _window: *mut c_void, _which: i32, _bitmap: *mut c_void) {}
        fn reference(&self, _window: *const c_void, _which: i32) -> *mut c_void {
            dummy()
        }
        fn set_reference(&self, _window: *mut c_void, _which: i32, _value: *mut c_void) {}
        fn set_value(&self, _window: *mut c_void, _which: i32, _value: *mut c_void) {}
        fn set_viewport(&self, _window: *mut c_void, _scene: *mut c_void, _join_child: bool) {}
        fn update(&self, _window: *mut c_void) {}
        fn move_window(&self, _window: *mut c_void, _x: i32, _y: i32, _w: i32, _h: i32) {}
        fn open(&self, _window: *const c_void) -> bool {
            false
        }
        fn closed(&self, _window: *const c_void) -> bool {
            true
        }
    }
}

/// The windows' host, installed with the sprite's and the scene's.
static WINDOW_STUB: window_stub::Stub = window_stub::Stub;

/// The scene elements' table, in the header's order.
static SCENE_STUB: susanoo_ruby::scene::SceneRuby = susanoo_ruby::scene::SceneRuby {
    screen_scene: scene_stub::screen_scene,
    viewport_scene: scene_stub::viewport_scene,
    dispose_hosted: scene_stub::dispose_hosted,
};

/// Every method `Sprite` defines (the C++ binding's set, from the surface
/// baseline), sorted: the port must not add or lose one.
const SPRITE_METHODS: [&str; 70] = [
    "angle",
    "angle=",
    "bitmap",
    "bitmap=",
    "blend_type",
    "blend_type=",
    "bush_depth",
    "bush_depth=",
    "bush_opacity",
    "bush_opacity=",
    "color",
    "color=",
    "dispose",
    "disposed?",
    "flash",
    "height",
    "invert",
    "invert=",
    "mirror",
    "mirror=",
    "opacity",
    "opacity=",
    "ox",
    "ox=",
    "oy",
    "oy=",
    "pattern",
    "pattern=",
    "pattern_blend_type",
    "pattern_blend_type=",
    "pattern_opacity",
    "pattern_opacity=",
    "pattern_scroll_x",
    "pattern_scroll_x=",
    "pattern_scroll_y",
    "pattern_scroll_y=",
    "pattern_tile",
    "pattern_tile=",
    "pattern_zoom_x",
    "pattern_zoom_x=",
    "pattern_zoom_y",
    "pattern_zoom_y=",
    "src_rect",
    "src_rect=",
    "tone",
    "tone=",
    "update",
    "viewport",
    "viewport=",
    "visible",
    "visible=",
    "wave_amp",
    "wave_amp=",
    "wave_length",
    "wave_length=",
    "wave_phase",
    "wave_phase=",
    "wave_speed",
    "wave_speed=",
    "width",
    "x",
    "x=",
    "y",
    "y=",
    "z",
    "z=",
    "zoom_x",
    "zoom_x=",
    "zoom_y",
    "zoom_y=",
];
