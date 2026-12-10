//! The engine's configuration, resolved in Rust (the old host ABI).
//!
//! `config.cpp` used to read the game's `mkxp.json`, the host's own file and
//! the user's copy, merge them, read `Game.ini`, apply the environment and the
//! clamps, and fill a `Config` of about seventy fields. The rules are
//! mkxp-z's, and they move here unchanged: the option table with its defaults,
//! `copyObject`'s merge (the JSON store's `merge`, json_host.rs), the
//! string lists, the RGSS version guess and the screen sizes, `Game.ini`
//! read as `INIConfiguration` read it, `prefPath` and `userConfPath`. The
//! engine keeps its struct; `Config::read` asks once and copies the answer.
//!
//! Order matters and is kept. Some values were read before the other files
//! were merged, and some before the game folder was entered: `rgssVersion`,
//! `defScreenW`/`H`, `execName`, the data paths, `gameFolder`, `allowSymlinks`,
//! `pathCache`, `iconPath` and the JIT options take the value from `mkxp.json`
//! and the host's file only; the user's copy cannot change them. The same
//! goes for the messages: a rejected option is reported once per merge that
//! sees it, as before.
//!
//! Paths are text here (the host's file system is UTF-8 too, fs_host.rs); a
//! byte string from the JSON is kept as bytes for the engine's values.

use std::collections::BTreeMap;
use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::fs::File;
use std::io::Read;
use std::panic::{self, AssertUnwindSafe};
use std::ptr;

use crate::encoding;
use crate::fs_host::HOST_FS;
use crate::json_host::HOST_JSON;

/// A byte string of the engine's values (JSON strings and file contents).
pub type Bytes = Vec<u8>;

/// `MKXPZ_CONFIG_FEATURE_EXTRA_SHADERS` in the old host ABI: the
/// engine has xBRZ, and its option is then part of the options.
pub const FEATURE_EXTRA_SHADERS: u32 = 1;

/// The name of the game's own file, and of the user's copy in the data folder.
const CONF_FILE: &str = "mkxp.json";
const GAME_FOLDER_FLAG: &[u8] = b"--mkxpz-game-folder=";
const CONFIG_FLAG: &[u8] = b"--mkxpz-config=";

/// The bitmap-relevant knobs of the resolved configuration: the values text
/// packets and bitmap creation carry, which only `Config` in C++ used to hold.
/// Recorded by [`record_knobs`] so the host's bitmap store can answer them
/// (`susanoo_ruby::bitmap::Bitmaps`).
static BITMAP_KNOBS: std::sync::RwLock<susanoo_ruby::bitmap::Knobs> =
    std::sync::RwLock::new(susanoo_ruby::bitmap::Knobs {
        enable_hires: false,
        texture_scaling_factor: 1.0,
        font_kerning: true,
        font_outline_crop: false,
        font_height_reporting: 0,
        bitmap_smooth_scaling: 0,
        bitmap_smooth_scaling_down: 0,
    });

/// The bitmap knobs of the configuration last resolved.
pub fn bitmap_knobs() -> susanoo_ruby::bitmap::Knobs {
    *BITMAP_KNOBS
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// `Config::framebufferScalingFactor` of the configuration last resolved: the
/// texel padding a tilemap's tile quads take (`TilemapPrivate::fillFrame`
/// read it into the frame's `inset`).
static FRAMEBUFFER_SCALING: std::sync::RwLock<f64> = std::sync::RwLock::new(1.0);

/// The framebuffer scaling factor of the configuration last resolved.
pub fn framebuffer_scaling() -> f64 {
    *FRAMEBUFFER_SCALING
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Default for an option, with the kind the engine's JSON gives it: a
/// fractional default is a number, a whole one an integer (Ruby sees Float
/// or Integer, as before).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum OptionDefault {
    Bool(bool),
    Int(i32),
    Num(f64),
    Text(&'static str),
    /// An array of strings, empty.
    List,
    /// The `bindingNames` object: the names of the keys a..r.
    Bindings,
}

/// The option table: the names mkxp.json uses, and their defaults. The
/// order is the order of the defaults object (JSON output sorts keys anyway).
pub const OPTIONS: &[(&str, OptionDefault)] = &[
    ("rgssVersion", OptionDefault::Int(0)),
    ("debugMode", OptionDefault::Bool(false)),
    ("displayFPS", OptionDefault::Bool(false)),
    ("printFPS", OptionDefault::Bool(false)),
    ("winResizable", OptionDefault::Bool(true)),
    ("fullscreen", OptionDefault::Bool(false)),
    ("fixedAspectRatio", OptionDefault::Bool(true)),
    ("smoothScaling", OptionDefault::Int(0)),
    ("smoothScalingDown", OptionDefault::Int(0)),
    ("bitmapSmoothScaling", OptionDefault::Int(0)),
    ("bitmapSmoothScalingDown", OptionDefault::Int(0)),
    ("smoothScalingMipmaps", OptionDefault::Bool(false)),
    ("bicubicSharpness", OptionDefault::Int(100)),
    // Only in the defaults when the engine has xBRZ (see `defaults`).
    ("xbrzScalingFactor", OptionDefault::Num(1.0)),
    ("enableHires", OptionDefault::Bool(false)),
    ("textureScalingFactor", OptionDefault::Num(1.0)),
    ("framebufferScalingFactor", OptionDefault::Num(1.0)),
    ("atlasScalingFactor", OptionDefault::Num(1.0)),
    ("vsync", OptionDefault::Bool(false)),
    ("defScreenW", OptionDefault::Int(0)),
    ("defScreenH", OptionDefault::Int(0)),
    ("windowTitle", OptionDefault::Text("")),
    ("fixedFramerate", OptionDefault::Int(0)),
    ("frameSkip", OptionDefault::Bool(false)),
    ("syncToRefreshrate", OptionDefault::Bool(false)),
    ("solidFonts", OptionDefault::List),
    ("renderer", OptionDefault::Int(0)),
    ("subImageFix", OptionDefault::Bool(false)),
    ("enableBlitting", OptionDefault::Bool(true)),
    ("integerScalingActive", OptionDefault::Bool(false)),
    ("integerScalingLastMile", OptionDefault::Bool(true)),
    ("maxTextureSize", OptionDefault::Int(0)),
    ("gameFolder", OptionDefault::Text("")),
    ("anyAltToggleFS", OptionDefault::Bool(false)),
    ("enableReset", OptionDefault::Bool(true)),
    ("enableSettings", OptionDefault::Bool(true)),
    ("allowSymlinks", OptionDefault::Bool(true)),
    ("dataPathOrg", OptionDefault::Text("")),
    ("dataPathApp", OptionDefault::Text("")),
    ("susanooDataPath", OptionDefault::Text("")),
    ("iconPath", OptionDefault::Text("")),
    ("execName", OptionDefault::Text("Game")),
    ("midiSoundFont", OptionDefault::Text("")),
    ("midiChorus", OptionDefault::Bool(false)),
    ("midiReverb", OptionDefault::Bool(false)),
    ("SESourceCount", OptionDefault::Int(6)),
    ("BGMTrackCount", OptionDefault::Int(1)),
    ("customScript", OptionDefault::Text("")),
    ("pathCache", OptionDefault::Bool(true)),
    ("useScriptNames", OptionDefault::Bool(true)),
    ("preloadScript", OptionDefault::List),
    ("postloadScript", OptionDefault::List),
    ("RTP", OptionDefault::List),
    ("patches", OptionDefault::List),
    ("fontSub", OptionDefault::List),
    ("fontScale", OptionDefault::Num(0.0)),
    ("fontKerning", OptionDefault::Bool(true)),
    ("fontHinting", OptionDefault::Int(3)), // TTF_HINTING_NONE
    ("fontHeightReporting", OptionDefault::Int(0)),
    ("fontOutlineCrop", OptionDefault::Bool(true)),
    ("rubyLoadpath", OptionDefault::List),
    ("JITEnable", OptionDefault::Bool(false)),
    ("JITVerboseLevel", OptionDefault::Int(0)),
    ("JITMaxCache", OptionDefault::Int(100)),
    ("JITMinCalls", OptionDefault::Int(10000)),
    ("YJITEnable", OptionDefault::Bool(false)),
    ("dumpAtlas", OptionDefault::Bool(false)),
    ("bindingNames", OptionDefault::Bindings),
];

/// The keys of `bindingNames`, in `Settings::binding_names` order.
const BINDING_KEYS: [&str; 8] = ["a", "b", "c", "x", "y", "z", "l", "r"];

/// The fallback text of a binding key (Input's names for the buttons).
const BINDING_NAMES: [&str; 8] = ["A", "B", "C", "X", "Y", "Z", "L", "R"];

// ---------------------------------------------------------------------------
// The table the engine receives.

// ---------------------------------------------------------------------------
// The table the engine receives.

/// `MkxpzConfigField` (the old host ABI): the members the engine's own
/// C++ still reads. Everything else the resolution keeps to itself.
pub mod field {
    pub const RGSS_VERSION: i32 = 0;
    pub const FULLSCREEN: i32 = 1;
    pub const ANY_ALT_TOGGLE_FS: i32 = 2;
    pub const DISPLAY_FPS: i32 = 3;
    pub const PRINT_FPS: i32 = 4;
    pub const ENABLE_RESET: i32 = 5;
    pub const ENABLE_SETTINGS: i32 = 6;
    pub const SYNC_TO_REFRESHRATE: i32 = 7;
    pub const JIT_ENABLED: i32 = 8;
    pub const JIT_VERBOSE_LEVEL: i32 = 9;
    pub const JIT_MAX_CACHE: i32 = 10;
    pub const JIT_MIN_CALLS: i32 = 11;
    pub const YJIT_ENABLED: i32 = 12;
    pub const USE_SCRIPT_NAMES: i32 = 13;
    pub const EDITOR_DEBUG: i32 = 14;
    pub const EDITOR_BATTLE_TEST: i32 = 15;

    pub const GAME_TITLE: i32 = 16;
    pub const GAME_SCRIPTS: i32 = 17;
    pub const WINDOW_TITLE: i32 = 18;
    pub const GAME_FOLDER: i32 = 19;
    pub const USER_CONF_PATH: i32 = 20;
    pub const CUSTOM_DATA_PATH: i32 = 21;
    pub const CUSTOM_SCRIPT: i32 = 22;

    pub const LAUNCH_ARGS: i32 = 23;
    pub const RUBY_LOADPATHS: i32 = 24;
    pub const PRELOAD_SCRIPTS: i32 = 25;
    pub const POSTLOAD_SCRIPTS: i32 = 26;
}

/// What a load answers (`MKXPZ_CONFIG_*`).
pub(crate) const CONFIG_OK: c_int = 0;
pub(crate) const CONFIG_FAILED: c_int = 1;
pub(crate) const CONFIG_GAME_FOLDER_FAILED: c_int = 2;

/// `MkxpzHostConfig` in the old host ABI.
#[repr(C)]
pub struct HostConfig {
    pub load: unsafe extern "C" fn(*mut c_void, c_int, *const *const c_char, u32) -> c_int,
    pub number: unsafe extern "C" fn(*mut c_void, i32) -> i32,
    pub set_number: unsafe extern "C" fn(*mut c_void, i32, i32),
    pub text: unsafe extern "C" fn(*mut c_void, i32) -> *const c_char,
    pub set_text: unsafe extern "C" fn(*mut c_void, i32, *const c_char),
    pub count: unsafe extern "C" fn(*mut c_void, i32) -> usize,
    pub item: unsafe extern "C" fn(*mut c_void, i32, usize) -> *const c_char,
    pub message_count: unsafe extern "C" fn(*mut c_void) -> usize,
    pub message: unsafe extern "C" fn(*mut c_void, usize) -> *const c_char,
    pub raw: unsafe extern "C" fn(*mut c_void) -> u64,
    pub error: unsafe extern "C" fn(*mut c_void) -> *const c_char,
    pub user: *mut c_void,
}

/// The engine's view of this table.
pub const HOST_CONFIG: HostConfig = HostConfig {
    load: c_load,
    number: c_number,
    set_number: c_set_number,
    text: c_text,
    set_text: c_set_text,
    count: c_count,
    item: c_item,
    message_count: c_message_count,
    message: c_message,
    raw: c_raw,
    error: c_error,
    user: std::ptr::null_mut(),
};

// ---------------------------------------------------------------------------
// The file system, behind a seam the tests can replace.

/// What the resolution asks of the process: files, the working directory,
/// paths, the preference folder and the environment.
pub trait Env {
    /// True for a path naming something that exists and is not a directory.
    fn file_exists(&self, path: &str) -> bool;
    /// The bytes of a file, or None when it cannot be opened (as `fopen`
    /// fails). A read error after the open gives what was read.
    fn read_file(&self, path: &str) -> Option<Bytes>;
    /// Switches into the folder; false when it cannot be entered.
    fn enter_dir(&mut self, path: &str) -> bool;
    /// `normalizePath`: made absolute when asked, lexically normal, with '/'.
    fn normalize(&self, path: &str, absolute: bool) -> String;
    /// `prefPath`: the per-user folder for org and app, created as needed,
    /// with a trailing slash; empty when there is none.
    fn pref_path(&self, org: &str, app: &str) -> String;
    /// An environment variable, as text.
    fn var(&self, name: &str) -> Option<String>;
}

/// The process itself: the host's file system table, and std for the rest.
pub struct RealEnv;

impl Env for RealEnv {
    fn file_exists(&self, path: &str) -> bool {
        let Ok(path) = CString::new(path) else {
            return false;
        };
        // SAFETY: the table is the host's own; the string lives for the call.
        unsafe { (HOST_FS.file_exists)(HOST_FS.user, path.as_ptr()) != 0 }
    }

    fn read_file(&self, path: &str) -> Option<Bytes> {
        let mut file = File::open(path).ok()?;
        let mut bytes = Vec::new();
        // A read error keeps what came before it, as the stream did.
        let _ = file.read_to_end(&mut bytes);
        Some(bytes)
    }

    fn enter_dir(&mut self, path: &str) -> bool {
        let Ok(path) = CString::new(path) else {
            return false;
        };
        // SAFETY: as for file_exists.
        unsafe { (HOST_FS.set_current_directory)(HOST_FS.user, path.as_ptr()) != 0 }
    }

    fn normalize(&self, path: &str, absolute: bool) -> String {
        let fallback = || path.replace('\\', "/");
        let Ok(c_path) = CString::new(path) else {
            return fallback();
        };
        // SAFETY: as for file_exists; the result is freed through the table.
        unsafe {
            let text =
                (HOST_FS.normalize_path)(HOST_FS.user, c_path.as_ptr(), 0, c_int::from(absolute));
            if text.is_null() {
                return fallback();
            }
            let out = CStr::from_ptr(text).to_string_lossy().into_owned();
            (HOST_FS.free_string)(HOST_FS.user, text);
            out
        }
    }

    fn pref_path(&self, org: &str, app: &str) -> String {
        let base = match std::env::var_os("XDG_DATA_HOME") {
            Some(xdg) if !xdg.is_empty() => xdg.to_string_lossy().into_owned(),
            _ => match std::env::var_os("HOME") {
                Some(home) if !home.is_empty() => {
                    format!("{}/.local/share", home.to_string_lossy())
                }
                _ => return String::new(),
            },
        };
        if !make_folder(&base) {
            return String::new();
        }
        let mut folder = base;
        if !org.is_empty() {
            folder = format!("{folder}/{org}");
            if !make_folder(&folder) {
                return String::new();
            }
        }
        folder = format!("{folder}/{app}");
        if !make_folder(&folder) {
            return String::new();
        }
        format!("{folder}/")
    }

    fn var(&self, name: &str) -> Option<String> {
        std::env::var(name).ok()
    }
}

/// `makeFolder`: a folder with mode 0700, created if missing; true when it
/// exists afterwards (a path that is a file counts, as EEXIST did).
fn make_folder(path: &str) -> bool {
    #[cfg_attr(not(unix), allow(unused_mut))]
    let mut builder = std::fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    match builder.create(path) {
        Ok(()) => true,
        Err(err) => err.kind() == std::io::ErrorKind::AlreadyExists,
    }
}

// ---------------------------------------------------------------------------
// The JSON store, through its table (json_host.rs). Every handle here is the
// store's: borrowed for members and elements, owned otherwise.

mod store {
    use super::*;

    /// `MkxpzJsonValue` kinds (the old host ABI).
    const KIND_BOOLEAN: c_int = 1;
    const KIND_NUMBER: c_int = 2;
    const KIND_STRING: c_int = 3;
    const KIND_ARRAY: c_int = 4;
    const KIND_OBJECT: c_int = 5;
    const KIND_INTEGER: c_int = 6;

    pub fn object() -> u64 {
        // SAFETY: the host's table; no pointers are passed.
        unsafe { (HOST_JSON.object)(HOST_JSON.user) }
    }

    pub fn array() -> u64 {
        // SAFETY: as for object.
        unsafe { (HOST_JSON.array)(HOST_JSON.user) }
    }

    pub fn boolean(value: bool) -> u64 {
        // SAFETY: as for object.
        unsafe { (HOST_JSON.boolean)(HOST_JSON.user, c_int::from(value)) }
    }

    pub fn integer(value: i32) -> u64 {
        // SAFETY: as for object.
        unsafe { (HOST_JSON.integer)(HOST_JSON.user, value) }
    }

    pub fn number(value: f64) -> u64 {
        // SAFETY: as for object.
        unsafe { (HOST_JSON.number)(HOST_JSON.user, value) }
    }

    pub fn string(bytes: &[u8]) -> u64 {
        // SAFETY: the table copies the bytes; the slice lives for the call.
        unsafe { (HOST_JSON.string)(HOST_JSON.user, bytes.as_ptr().cast::<c_char>(), bytes.len()) }
    }

    pub fn release(value: u64) {
        // SAFETY: the caller owns the handle and releases it once.
        unsafe { (HOST_JSON.release)(HOST_JSON.user, value) }
    }

    pub fn duplicate(value: u64) -> u64 {
        // SAFETY: the handle is live (the caller's).
        unsafe { (HOST_JSON.duplicate)(HOST_JSON.user, value) }
    }

    pub fn kind(value: u64) -> c_int {
        // SAFETY: as for duplicate.
        unsafe { (HOST_JSON.kind)(HOST_JSON.user, value) }
    }

    /// Whether the handle is an object (`MKXPZ_JSON_OBJECT`).
    pub fn is_object(value: u64) -> bool {
        kind(value) == KIND_OBJECT
    }

    fn is_number(value: u64) -> bool {
        matches!(kind(value), KIND_NUMBER | KIND_INTEGER)
    }

    /// An object's member, borrowed; 0 when there is none.
    pub fn member(object: u64, key: &str) -> u64 {
        let Ok(key) = CString::new(key) else {
            return 0;
        };
        // SAFETY: the key is NUL-terminated for the call; insert is off.
        unsafe { (HOST_JSON.member)(HOST_JSON.user, object, key.as_ptr(), 0) }
    }

    /// Sets an object's member; the value is moved in.
    pub fn set_member(object: u64, key: &str, value: u64) {
        let key = CString::new(key).expect("option names have no NUL");
        // SAFETY: the value is moved into the store.
        unsafe { (HOST_JSON.set_member)(HOST_JSON.user, object, key.as_ptr(), value) }
    }

    pub fn element(array: u64, index: usize) -> u64 {
        let index = c_int::try_from(index).unwrap_or(c_int::MAX);
        // SAFETY: the handle is live; the result is borrowed.
        unsafe { (HOST_JSON.element)(HOST_JSON.user, array, index) }
    }

    pub fn size(value: u64) -> usize {
        // SAFETY: the handle is live.
        usize::try_from(unsafe { (HOST_JSON.size)(HOST_JSON.user, value) }).unwrap_or(0)
    }

    /// The bytes of a string value; None for any other type.
    pub fn text(value: u64) -> Option<Bytes> {
        if kind(value) != KIND_STRING {
            return None;
        }
        let mut size = 0usize;
        // SAFETY: the text lives while the value does; it is copied at once.
        unsafe {
            let data = (HOST_JSON.string_value)(HOST_JSON.user, value, &mut size);
            if data.is_null() {
                return None;
            }
            Some(std::slice::from_raw_parts(data.cast::<u8>(), size).to_vec())
        }
    }

    /// The truncated integer of a number, or `fallback` for another type.
    pub fn int_or(value: u64, fallback: i32) -> i32 {
        if is_number(value) {
            // SAFETY: the handle is a number.
            unsafe { (HOST_JSON.integer_value)(HOST_JSON.user, value) }
        } else {
            fallback
        }
    }

    pub fn num_or(value: u64, fallback: f64) -> f64 {
        if is_number(value) {
            // SAFETY: the handle is a number.
            unsafe { (HOST_JSON.number_value)(HOST_JSON.user, value) }
        } else {
            fallback
        }
    }

    pub fn bool_or(value: u64, fallback: bool) -> bool {
        if kind(value) == KIND_BOOLEAN {
            // SAFETY: the handle is a boolean.
            unsafe { (HOST_JSON.boolean_value)(HOST_JSON.user, value) != 0 }
        } else {
            fallback
        }
    }

    /// `fillStringVec`: the strings of an array (other elements skipped), or
    /// the one string a string value holds.
    pub fn strings(value: u64) -> Vec<Bytes> {
        match kind(value) {
            KIND_ARRAY => (0..size(value))
                .filter_map(|index| text(element(value, index)))
                .collect(),
            KIND_STRING => text(value).into_iter().collect(),
            _ => Vec::new(),
        }
    }

    /// `copyObject`'s merge through the table: the rejected keys, joined
    /// with ", ", or None when either side is not an object.
    pub fn merge(dest: u64, src: u64) -> Option<String> {
        // SAFETY: both handles are live; the result is freed through the table.
        unsafe {
            let text = (HOST_JSON.merge)(HOST_JSON.user, dest, src);
            if text.is_null() {
                return None;
            }
            let out = CStr::from_ptr(text).to_string_lossy().into_owned();
            (HOST_JSON.free_string)(HOST_JSON.user, text);
            Some(out)
        }
    }

    /// Parses JSON5 text into an owned value, or the reason it was refused.
    pub fn parse(text: &[u8]) -> Result<u64, String> {
        let mut error: *mut c_char = std::ptr::null_mut();
        // SAFETY: the text is copied by the table; on failure the error is
        // freed here.
        unsafe {
            let value = (HOST_JSON.parse)(
                HOST_JSON.user,
                text.as_ptr().cast::<c_char>(),
                text.len(),
                &mut error,
            );
            if value != 0 {
                return Ok(value);
            }
            let message = if error.is_null() {
                "JSON parse error".to_string()
            } else {
                let message = CStr::from_ptr(error).to_string_lossy().into_owned();
                (HOST_JSON.free_string)(HOST_JSON.user, error);
                message
            };
            Err(message)
        }
    }

    /// The option table as the defaults object. xBRZ's option is there only
    /// when the engine has xBRZ, as the engine's own list had it.
    pub fn defaults(features: u32) -> u64 {
        let object = object();
        for (name, default) in OPTIONS {
            if *name == "xbrzScalingFactor" && features & FEATURE_EXTRA_SHADERS == 0 {
                continue;
            }
            let value = match *default {
                OptionDefault::Bool(value) => boolean(value),
                OptionDefault::Int(value) => integer(value),
                OptionDefault::Num(value) => number(value),
                OptionDefault::Text(value) => string(value.as_bytes()),
                OptionDefault::List => array(),
                OptionDefault::Bindings => object_of_defaults(),
            };
            set_member(object, name, value);
        }
        object
    }

    /// The `bindingNames` default: the eight keys with their names.
    fn object_of_defaults() -> u64 {
        let bindings = object();
        for (key, name) in BINDING_KEYS.iter().zip(BINDING_NAMES) {
            set_member(bindings, key, string(name.as_bytes()));
        }
        bindings
    }

    /// The default an option has, for a read that finds nothing usable.
    pub fn default_of(name: &str) -> OptionDefault {
        OPTIONS
            .iter()
            .find(|(key, _)| *key == name)
            .map(|(_, default)| *default)
            .unwrap_or(OptionDefault::Bool(false))
    }

    fn default_int(name: &str) -> i32 {
        match default_of(name) {
            OptionDefault::Int(value) => value,
            OptionDefault::Num(value) => value as i32,
            _ => 0,
        }
    }

    fn default_num(name: &str) -> f64 {
        match default_of(name) {
            OptionDefault::Num(value) => value,
            OptionDefault::Int(value) => f64::from(value),
            _ => 0.0,
        }
    }

    fn default_bool(name: &str) -> bool {
        match default_of(name) {
            OptionDefault::Bool(value) => value,
            _ => false,
        }
    }

    fn default_text(name: &str) -> Bytes {
        match default_of(name) {
            OptionDefault::Text(value) => value.as_bytes().to_vec(),
            _ => Vec::new(),
        }
    }

    /// The option's value in an object, read as the engine's `as_*` did; the
    /// table's default when the member is absent or of another type.
    pub fn int(object: u64, name: &str) -> i32 {
        int_or(member(object, name), default_int(name))
    }

    pub fn num(object: u64, name: &str) -> f64 {
        num_or(member(object, name), default_num(name))
    }

    pub fn boolean_option(object: u64, name: &str) -> bool {
        bool_or(member(object, name), default_bool(name))
    }

    pub fn text_option(object: u64, name: &str) -> Bytes {
        text(member(object, name)).unwrap_or_else(|| default_text(name))
    }

    pub fn list(object: u64, name: &str) -> Vec<Bytes> {
        strings(member(object, name))
    }
}

// ---------------------------------------------------------------------------
// The engine's option values (Config's fields), natural Rust types.

/// The values the engine reads, as they stand after the resolution. Field
/// names are the Rust forms of the Config fields (and of the ABI's).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Settings {
    pub editor_debug: bool,
    pub editor_battle_test: bool,
    pub launch_args: Vec<Bytes>,

    pub rgss_version: i32,
    pub game_folder: Bytes,
    pub data_path_org: Bytes,
    pub data_path_app: Bytes,
    pub susanoo_data_path: Bytes,
    pub icon_path: Bytes,
    pub exec_name: Bytes,
    pub allow_symlinks: bool,
    pub path_cache: bool,
    pub jit_enabled: bool,
    pub jit_verbose_level: i32,
    pub jit_max_cache: i32,
    pub jit_min_calls: i32,
    pub yjit_enabled: bool,
    pub def_screen_w: i32,
    pub def_screen_h: i32,

    pub game_title: Bytes,
    pub game_scripts: Bytes,
    pub custom_data_path: Bytes,
    pub user_conf_path: Bytes,

    pub debug_mode: bool,
    pub win_console: bool,
    pub renderer: i32,
    pub display_fps: bool,
    pub print_fps: bool,
    pub win_resizable: bool,
    pub fullscreen: bool,
    pub fixed_aspect_ratio: bool,
    pub smooth_scaling: i32,
    pub smooth_scaling_down: i32,
    pub bitmap_smooth_scaling: i32,
    pub bitmap_smooth_scaling_down: i32,
    pub smooth_scaling_mipmaps: bool,
    pub bicubic_sharpness: i32,
    pub xbrz_scaling_factor: f64,
    pub enable_hires: bool,
    pub texture_scaling_factor: f64,
    pub framebuffer_scaling_factor: f64,
    pub atlas_scaling_factor: f64,
    pub vsync: bool,
    pub window_title: Bytes,
    pub fixed_framerate: i32,
    pub frame_skip: bool,
    pub sync_to_refreshrate: bool,
    pub solid_fonts: Vec<Bytes>,
    pub sub_image_fix: bool,
    pub enable_blitting: bool,
    pub integer_scaling_active: bool,
    pub integer_scaling_last_mile: bool,
    pub max_texture_size: i32,
    pub manual_folder_select: bool,
    pub any_alt_toggle_fs: bool,
    pub enable_reset: bool,
    pub enable_settings: bool,
    pub midi_sound_font: Bytes,
    pub midi_chorus: bool,
    pub midi_reverb: bool,
    pub se_source_count: i32,
    pub bgm_track_count: i32,
    pub use_script_names: bool,
    pub custom_script: Bytes,
    pub preload_scripts: Vec<Bytes>,
    pub postload_scripts: Vec<Bytes>,
    pub rtps: Vec<Bytes>,
    pub patches: Vec<Bytes>,
    pub font_subs: Vec<Bytes>,
    pub font_scale: f64,
    pub font_kerning: bool,
    pub font_hinting: i32,
    pub font_height_reporting: i32,
    pub font_outline_crop: bool,
    pub ruby_loadpaths: Vec<Bytes>,
    pub dump_atlas: bool,
    /// The keys a, b, c, x, y, z, l, r (`kbActionNames`).
    pub binding_names: [Bytes; 8],

    /// The game folder could not be entered: the engine throws.
    pub game_folder_failed: bool,
}

// ---------------------------------------------------------------------------
// The arguments the engine's own command line carries.

/// `Config::read`'s reading of argv: the editor flags, the two file flags
/// and the arguments the game is started with.
#[derive(Debug, Default, PartialEq)]
pub struct Arguments {
    pub editor_debug: bool,
    pub editor_battle_test: bool,
    /// The last --mkxpz-game-folder= (possibly empty), when there was one.
    pub game_folder: Option<Bytes>,
    /// The last --mkxpz-config= (empty when there was none).
    pub host_conf: Bytes,
    pub launch_args: Vec<Bytes>,
}

impl Arguments {
    /// argv[0] is the program; the flags are not passed on, and `debug` is
    /// the engine's own word (`test` and `btest` go on to the game).
    pub fn parse(argv: &[Bytes]) -> Self {
        let mut out = Self::default();
        if argv.len() <= 1 {
            return out;
        }
        match argv[1].as_slice() {
            b"debug" | b"test" => out.editor_debug = true,
            b"btest" => out.editor_battle_test = true,
            _ => {}
        }
        for arg in &argv[1..] {
            if let Some(folder) = arg.strip_prefix(GAME_FOLDER_FLAG) {
                out.game_folder = Some(folder.to_vec());
                continue;
            }
            if let Some(path) = arg.strip_prefix(CONFIG_FLAG) {
                out.host_conf = path.to_vec();
                continue;
            }
            if arg.as_slice() != b"debug" {
                out.launch_args.push(arg.clone());
            }
        }
        out
    }
}

// ---------------------------------------------------------------------------
// Files: mkxp.json and Game.ini.

/// `copyObject(dest, src, name)`: src's members replace dest's by the store's
/// rules; a rejected option is reported in `messages`, as Debug() printed it.
fn copy_object(dest: u64, src: u64, name: &str, messages: &mut Vec<String>) {
    if !store::is_object(src) {
        return;
    }
    if let Some(rejected) = store::merge(dest, src).filter(|rejected| !rejected.is_empty()) {
        messages.push(format!(
            "Invalid variable in configuration: {name} {rejected}"
        ));
    }
}

/// `readConfFile`: the object in the file at path, or an empty object when
/// there is no such file or it does not parse (the reason is reported).
pub fn read_conf(env: &dyn Env, path: &str, messages: &mut Vec<String>) -> u64 {
    read_conf_as(env, path, path, messages)
}

/// `read_conf` for a file read from `path` but reported as `shown`: the game's
/// own mkxp.json is read from its folder and still named `mkxp.json`.
fn read_conf_as(env: &dyn Env, path: &str, shown: &str, messages: &mut Vec<String>) -> u64 {
    if !env.file_exists(path) {
        return store::object();
    }
    // The stream of a file that cannot be read gives no text, and so no
    // error: an empty document is what the engine then parses.
    let raw = env.read_file(path).unwrap_or_default();
    let Some(text) = encoding::to_utf8(&raw, None) else {
        messages.push(format!("Failed to parse {shown} : Unknown encoding"));
        return store::object();
    };
    match store::parse(text.as_bytes()) {
        Ok(value) if store::is_object(value) => value,
        Ok(value) => {
            store::release(value);
            store::object()
        }
        Err(reason) => {
            messages.push(format!("Failed to parse {shown} : {reason}"));
            store::object()
        }
    }
}

/// `INIConfiguration::load` and `getStringProperty`, on bytes. Sections and
/// names are matched in lower case, values are trimmed, a later property
/// replaces an earlier one. The engine read the file with `std::getline`,
/// which made one quirk: a last line with no newline is never processed.
#[derive(Debug, Default, PartialEq)]
pub struct Ini {
    properties: BTreeMap<(Bytes, Bytes), Bytes>,
}

impl Ini {
    pub fn parse(bytes: &[u8]) -> Self {
        let mut ini = Self::default();
        let mut section: Bytes = Vec::new();
        let mut pos = 0usize;
        let (mut line, mut eof) = get_line(bytes, &mut pos);
        while !eof {
            if line.first() == Some(&b'[') {
                let end = line.iter().rposition(|&c| c == b']');
                section = match end {
                    Some(end) => line[1..end].to_vec(),
                    None => line[1..].to_vec(),
                };
            } else if line.first() != Some(&b'#') && line.len() > 2 {
                let mut text = line.clone();
                if text.last() == Some(&b'\r') {
                    text.pop();
                }
                if let Some(equals) = text.iter().position(|&c| c == b'=') {
                    let name = trim(&text[..equals]).to_ascii_lowercase();
                    let value = trim(&text[equals + 1..]);
                    ini.properties
                        .insert((section.to_ascii_lowercase(), name), value);
                }
            }
            (line, eof) = get_line(bytes, &mut pos);
        }
        ini
    }

    /// The property, or empty when the section or the property is missing.
    pub fn get(&self, section: &str, name: &str) -> Bytes {
        self.properties
            .get(&(
                section.as_bytes().to_ascii_lowercase(),
                name.as_bytes().to_ascii_lowercase(),
            ))
            .cloned()
            .unwrap_or_default()
    }
}

/// One `std::getline`: the line without its newline, and whether the stream
/// is at its end afterwards (true for a last line with no newline, and for
/// reading past the end).
fn get_line(bytes: &[u8], pos: &mut usize) -> (Bytes, bool) {
    if *pos >= bytes.len() {
        return (Vec::new(), true);
    }
    let start = *pos;
    while *pos < bytes.len() && bytes[*pos] != b'\n' {
        *pos += 1;
    }
    let line = bytes[start..*pos].to_vec();
    if *pos < bytes.len() {
        *pos += 1;
        (line, false)
    } else {
        (line, true)
    }
}

/// The characters `trim` removes: tab, newline, vertical tab, form feed, CR
/// and space.
fn trim(text: &[u8]) -> Bytes {
    const WHITE: &[u8] = b"\t\n\x0b\x0c\r ";
    let start = text
        .iter()
        .position(|c| !WHITE.contains(c))
        .unwrap_or(text.len());
    let end = text
        .iter()
        .rposition(|c| !WHITE.contains(c))
        .map_or(start, |last| last + 1);
    text[start..end.max(start)].to_vec()
}

/// The RGSS version a scripts file name says: `.rvdata` is 2, `.rvdata2` is
/// 3, anything else 1. The search skips the first character (as the engine
/// did), so a name that is only ".rvdata" matches at the start.
pub fn rgss_from_scripts(scripts: &[u8]) -> i32 {
    if scripts.is_empty() {
        return 1;
    }
    let mut at = scripts.len();
    loop {
        at -= 1;
        if at == 0 || scripts[at] == b'.' {
            break;
        }
    }
    let tail = &scripts[at..];
    let tail = tail.split(|&c| c == 0).next().unwrap_or(&[]);
    match tail {
        b".rvdata" => 2,
        b".rvdata2" => 3,
        _ => 1,
    }
}

/// `setupScreenSize`: a size of 0 or less becomes the RGSS default.
pub fn screen_size(rgss_version: i32, width: i32, height: i32) -> (i32, i32) {
    let width = if width <= 0 {
        if rgss_version == 1 { 640 } else { 544 }
    } else {
        width
    };
    let height = if height <= 0 {
        if rgss_version == 1 { 480 } else { 416 }
    } else {
        height
    };
    (width, height)
}

/// Clamps a value to [min, max], as util.h's clamp does.
fn clamp_to<T: PartialOrd>(value: T, min: T, max: T) -> T {
    if value < min {
        min
    } else if value > max {
        max
    } else {
        value
    }
}

/// The values read before the game folder is entered (see the module notes).
#[derive(Clone, Debug, Default)]
struct Early {
    game_folder: Bytes,
    data_path_org: Bytes,
    data_path_app: Bytes,
    susanoo_data_path: Bytes,
    icon_path: Bytes,
    exec_name: Bytes,
    allow_symlinks: bool,
    path_cache: bool,
    jit_enabled: bool,
    jit_verbose_level: i32,
    jit_max_cache: i32,
    jit_min_calls: i32,
    yjit_enabled: bool,
    rgss_version: i32,
    def_screen_w: i32,
    def_screen_h: i32,
}

impl Early {
    fn read(root: u64) -> Self {
        Self {
            game_folder: store::text_option(root, "gameFolder"),
            data_path_org: store::text_option(root, "dataPathOrg"),
            data_path_app: store::text_option(root, "dataPathApp"),
            susanoo_data_path: store::text_option(root, "susanooDataPath"),
            icon_path: store::text_option(root, "iconPath"),
            exec_name: store::text_option(root, "execName"),
            allow_symlinks: store::boolean_option(root, "allowSymlinks"),
            path_cache: store::boolean_option(root, "pathCache"),
            jit_enabled: store::boolean_option(root, "JITEnable"),
            jit_verbose_level: store::int(root, "JITVerboseLevel"),
            jit_max_cache: store::int(root, "JITMaxCache"),
            jit_min_calls: store::int(root, "JITMinCalls"),
            yjit_enabled: store::boolean_option(root, "YJITEnable"),
            rgss_version: store::int(root, "rgssVersion"),
            def_screen_w: store::int(root, "defScreenW"),
            def_screen_h: store::int(root, "defScreenH"),
        }
    }
}

/// What `readGameINI` settles: the title and scripts, the folders and the
/// screen, and the RGSS version (guessed when the file said 0).
struct GameIni {
    title: Bytes,
    scripts: Bytes,
    data_path_org: Bytes,
    data_path_app: Bytes,
    custom_data_path: Bytes,
    rgss_version: i32,
    def_screen_w: i32,
    def_screen_h: i32,
}

/// `readGameINI`, without the custom-script branch: the engine tested
/// customScript there before it was ever set, so that branch could not run.
fn read_game_ini(env: &dyn Env, early: &Early, messages: &mut Vec<String>) -> GameIni {
    let ini_name = format!("{}.ini", String::from_utf8_lossy(&early.exec_name));
    let mut title: Bytes = Vec::new();
    let mut scripts: Bytes = Vec::new();

    match env.read_file(&ini_name) {
        Some(bytes) => {
            let ini = Ini::parse(&bytes);
            title = ini.get("Game", "Title");
            scripts = ini.get("Game", "Scripts");
            for byte in &mut scripts {
                if *byte == b'\\' {
                    *byte = b'/';
                }
            }
            if title.is_empty() {
                messages.push(format!("{ini_name}: Could not find Game.Title"));
            }
            if scripts.is_empty() {
                messages.push(format!("{ini_name}: Could not find Game.Scripts"));
            }
        }
        None => messages.push(format!("Could not read {ini_name}")),
    }

    let mut converted = true;
    match encoding::to_utf8(&title, None) {
        Some(text) => title = text.into_bytes(),
        None => {
            converted = false;
            messages.push(format!(
                "{ini_name}: Could not determine encoding of Game.Title"
            ));
        }
    }
    if title.is_empty() || !converted {
        title = b"mkxp-z".to_vec();
    }

    let mut data_path_org = early.data_path_org.clone();
    if data_path_org.is_empty() {
        data_path_org = b".".to_vec();
    }
    let mut data_path_app = early.data_path_app.clone();
    if data_path_app.is_empty() {
        data_path_app = title.clone();
    }

    let custom_data_path = if !early.susanoo_data_path.is_empty() {
        env.normalize(&String::from_utf8_lossy(&early.susanoo_data_path), true)
    } else {
        let pref = env.pref_path(
            &String::from_utf8_lossy(&data_path_org),
            &String::from_utf8_lossy(&data_path_app),
        );
        env.normalize(&pref, true)
    };

    let mut rgss_version = early.rgss_version;
    if rgss_version == 0 {
        rgss_version = 1;
        if !scripts.is_empty() {
            rgss_version = rgss_from_scripts(&scripts);
        }
    }
    let (def_screen_w, def_screen_h) =
        screen_size(rgss_version, early.def_screen_w, early.def_screen_h);

    GameIni {
        title,
        scripts,
        data_path_org,
        data_path_app,
        custom_data_path: custom_data_path.into_bytes(),
        rgss_version,
        def_screen_w,
        def_screen_h,
    }
}

fn flag(value: bool) -> i32 {
    i32::from(value)
}

/// Resolves the configuration: the same steps, in the same order, as the
/// engine's `Config::read`. Returns the messages for Debug() in order.
pub fn resolve_with(
    env: &mut dyn Env,
    argv: &[Bytes],
    features: u32,
) -> (Settings, Vec<String>, u64) {
    let args = Arguments::parse(argv);
    let mut messages: Vec<String> = Vec::new();
    let root = store::defaults(features);
    let mut settings = Settings {
        editor_debug: args.editor_debug,
        editor_battle_test: args.editor_battle_test,
        launch_args: args.launch_args.clone(),
        ..Settings::default()
    };

    // The host's file is read here, but its messages are reported where the
    // merge reports them, after the game's file's.
    let mut host_messages: Vec<String> = Vec::new();
    let host = if args.host_conf.is_empty() {
        store::object()
    } else {
        read_conf(
            env,
            &String::from_utf8_lossy(&args.host_conf),
            &mut host_messages,
        )
    };

    // The game's folder is known before anything is entered: the flag, else
    // the host's file. Without either, the game's file is in the working
    // directory, as it always was.
    let folder = args
        .game_folder
        .clone()
        .filter(|folder| !folder.is_empty())
        .unwrap_or_else(|| store::text_option(host, "gameFolder"));
    let base_path = if folder.is_empty() {
        CONF_FILE.to_string()
    } else {
        format!("{}/{CONF_FILE}", String::from_utf8_lossy(&folder))
    };

    // The game's own mkxp.json; only its bindingNames are merged as a whole
    // object, and only this file's.
    let base = read_conf_as(env, &base_path, CONF_FILE, &mut messages);
    copy_object(root, base, "", &mut messages);
    let root_bindings = store::member(root, "bindingNames");
    let base_bindings = store::member(base, "bindingNames");
    copy_object(
        root_bindings,
        base_bindings,
        "bindingNames .",
        &mut messages,
    );
    store::release(base);

    messages.append(&mut host_messages);
    copy_object(root, host, "", &mut messages);
    if let Some(folder) = args
        .game_folder
        .as_ref()
        .filter(|folder| !folder.is_empty())
    {
        store::set_member(root, "gameFolder", store::string(folder));
    }

    let early = Early::read(root);
    settings.game_folder = early.game_folder.clone();
    settings.data_path_org = early.data_path_org.clone();
    settings.data_path_app = early.data_path_app.clone();
    settings.susanoo_data_path = early.susanoo_data_path.clone();
    settings.icon_path = early.icon_path.clone();
    settings.exec_name = early.exec_name.clone();
    settings.allow_symlinks = early.allow_symlinks;
    settings.path_cache = early.path_cache;
    settings.jit_enabled = early.jit_enabled;
    settings.jit_verbose_level = early.jit_verbose_level;
    settings.jit_max_cache = early.jit_max_cache;
    settings.jit_min_calls = early.jit_min_calls;
    settings.yjit_enabled = early.yjit_enabled;

    // Enter the game folder; the engine throws when it cannot.
    if !early.game_folder.is_empty() && !env.enter_dir(&String::from_utf8_lossy(&early.game_folder))
    {
        settings.game_folder_failed = true;
        store::release(host);
        store::release(root);
        return (settings, messages, 0);
    }

    let ini = read_game_ini(env, &early, &mut messages);
    settings.game_title = ini.title.clone();
    settings.game_scripts = ini.scripts.clone();
    settings.data_path_org = ini.data_path_org.clone();
    settings.data_path_app = ini.data_path_app.clone();
    settings.custom_data_path = ini.custom_data_path.clone();
    settings.rgss_version = ini.rgss_version;
    settings.def_screen_w = ini.def_screen_w;
    settings.def_screen_h = ini.def_screen_h;

    // The user's copy in the data folder; the host's file wins over it again.
    let user_path = env.normalize(
        &format!(
            "{}/{CONF_FILE}",
            String::from_utf8_lossy(&ini.custom_data_path)
        ),
        true,
    );
    settings.user_conf_path = user_path.clone().into_bytes();
    let user = read_conf(env, &user_path, &mut messages);
    copy_object(root, user, "", &mut messages);
    copy_object(root, host, "", &mut messages);
    store::release(user);
    store::release(host);

    // The options read after the merges.
    let s = &mut settings;
    s.debug_mode = store::boolean_option(root, "debugMode");
    s.display_fps = store::boolean_option(root, "displayFPS");
    s.print_fps = store::boolean_option(root, "printFPS");
    s.fullscreen = store::boolean_option(root, "fullscreen");
    s.fixed_aspect_ratio = store::boolean_option(root, "fixedAspectRatio");
    s.smooth_scaling = store::int(root, "smoothScaling");
    s.smooth_scaling_down = store::int(root, "smoothScalingDown");
    s.bitmap_smooth_scaling = store::int(root, "bitmapSmoothScaling");
    s.bitmap_smooth_scaling_down = store::int(root, "bitmapSmoothScalingDown");
    s.smooth_scaling_mipmaps = store::boolean_option(root, "smoothScalingMipmaps");
    s.bicubic_sharpness = store::int(root, "bicubicSharpness");
    if features & FEATURE_EXTRA_SHADERS != 0 {
        // Read as an integer, as the engine always did.
        s.xbrz_scaling_factor = f64::from(store::int(root, "xbrzScalingFactor"));
    }
    s.enable_hires = store::boolean_option(root, "enableHires");
    s.texture_scaling_factor = store::num(root, "textureScalingFactor");
    s.framebuffer_scaling_factor = store::num(root, "framebufferScalingFactor");
    s.atlas_scaling_factor = store::num(root, "atlasScalingFactor");
    s.win_resizable = store::boolean_option(root, "winResizable");
    s.vsync = store::boolean_option(root, "vsync");
    s.window_title = store::text_option(root, "windowTitle");
    s.fixed_framerate = store::int(root, "fixedFramerate");
    s.frame_skip = store::boolean_option(root, "frameSkip");
    s.sync_to_refreshrate = store::boolean_option(root, "syncToRefreshrate");
    s.solid_fonts = lowercase_all(store::list(root, "solidFonts"));
    s.renderer = store::int(root, "renderer");
    s.sub_image_fix = store::boolean_option(root, "subImageFix");
    s.enable_blitting = store::boolean_option(root, "enableBlitting");
    s.integer_scaling_active = store::boolean_option(root, "integerScalingActive");
    s.integer_scaling_last_mile = store::boolean_option(root, "integerScalingLastMile");
    s.max_texture_size = store::int(root, "maxTextureSize");
    s.any_alt_toggle_fs = store::boolean_option(root, "anyAltToggleFS");
    s.enable_reset = store::boolean_option(root, "enableReset");
    s.enable_settings = store::boolean_option(root, "enableSettings");
    s.midi_sound_font = store::text_option(root, "midiSoundFont");
    s.midi_chorus = store::boolean_option(root, "midiChorus");
    s.midi_reverb = store::boolean_option(root, "midiReverb");
    s.se_source_count = store::int(root, "SESourceCount");
    s.bgm_track_count = store::int(root, "BGMTrackCount");
    s.custom_script = store::text_option(root, "customScript");
    s.use_script_names = store::boolean_option(root, "useScriptNames");
    s.dump_atlas = store::boolean_option(root, "dumpAtlas");
    s.preload_scripts = store::list(root, "preloadScript");
    s.postload_scripts = store::list(root, "postloadScript");
    s.rtps = store::list(root, "RTP");
    s.patches = store::list(root, "patches");
    s.font_subs = lowercase_all(store::list(root, "fontSub"));
    s.font_scale = store::num(root, "fontScale");
    s.font_kerning = store::boolean_option(root, "fontKerning");
    s.font_hinting = store::int(root, "fontHinting");
    s.font_height_reporting = store::int(root, "fontHeightReporting");
    s.font_outline_crop = store::boolean_option(root, "fontOutlineCrop");
    s.ruby_loadpaths = store::list(root, "rubyLoadpath");

    let bindings = store::member(root, "bindingNames");
    for (slot, key) in s.binding_names.iter_mut().zip(BINDING_KEYS) {
        *slot = store::text(store::member(bindings, key)).unwrap_or_default();
    }

    // The clamps, the environment, the window title's default.
    s.rgss_version = clamp_to(s.rgss_version, 0, 3);
    s.se_source_count = clamp_to(s.se_source_count, 1, 64);
    s.bgm_track_count = clamp_to(s.bgm_track_count, 1, 16);
    s.win_console = env_bool(env, "MKXPZ_WINDOWS_CONSOLE", s.editor_debug);
    s.manual_folder_select = env_bool(env, "MKXPZ_FOLDER_SELECT", false);
    if s.window_title.is_empty() {
        s.window_title = s.game_title.clone();
    }

    (settings, messages, root)
}

/// `getEnvironmentBool`: "0" and "1" are read, anything else is the default.
fn env_bool(env: &dyn Env, name: &str, default: bool) -> bool {
    match env.var(name).as_deref() {
        Some("0") => false,
        Some("1") => true,
        _ => default,
    }
}

/// `tolower` over every string of a list (ASCII, as the C locale has it).
fn lowercase_all(items: Vec<Bytes>) -> Vec<Bytes> {
    items
        .into_iter()
        .map(|item| item.to_ascii_lowercase())
        .collect()
}

// ---------------------------------------------------------------------------
// The resolution the engine reads.

/// One resolution: the settings, the text behind them and the merged options
/// (the raw JSON Ruby reads). It is the process's configuration: a new load
/// replaces it, and the pointers a call handed out die with it.
pub struct Resolution {
    settings: Settings,
    /// The text fields, by `field`; the entries keep their address while the
    /// collection lives.
    texts: BTreeMap<i32, CString>,
    /// The list fields, by `field`.
    lists: BTreeMap<i32, Vec<CString>>,
    /// What the engine prints with Debug() after the load.
    messages: Vec<CString>,
    /// The merged options; released with the resolution.
    root: u64,
}

impl Drop for Resolution {
    fn drop(&mut self) {
        store::release(self.root);
    }
}

impl Resolution {
    /// The resolution of the settings, with its text packed.
    fn new(settings: Settings, messages: Vec<String>, root: u64) -> Self {
        let mut resolution = Resolution {
            settings,
            texts: BTreeMap::new(),
            lists: BTreeMap::new(),
            messages: messages
                .iter()
                .map(|message| CString::new(message.as_str()).unwrap_or_default())
                .collect(),
            root,
        };
        resolution.pack();
        resolution
    }

    /// Rebuilds the text and the lists from the settings.
    fn pack(&mut self) {
        let s = &self.settings;
        let texts: [(i32, &Bytes); 7] = [
            (field::GAME_TITLE, &s.game_title),
            (field::GAME_SCRIPTS, &s.game_scripts),
            (field::WINDOW_TITLE, &s.window_title),
            (field::GAME_FOLDER, &s.game_folder),
            (field::USER_CONF_PATH, &s.user_conf_path),
            (field::CUSTOM_DATA_PATH, &s.custom_data_path),
            (field::CUSTOM_SCRIPT, &s.custom_script),
        ];
        for (id, bytes) in texts {
            self.texts.insert(id, text_of(bytes));
        }
        let lists: [(i32, &Vec<Bytes>); 4] = [
            (field::LAUNCH_ARGS, &s.launch_args),
            (field::RUBY_LOADPATHS, &s.ruby_loadpaths),
            (field::PRELOAD_SCRIPTS, &s.preload_scripts),
            (field::POSTLOAD_SCRIPTS, &s.postload_scripts),
        ];
        for (id, items) in lists {
            self.lists
                .insert(id, items.iter().map(|item| text_of(item)).collect());
        }
    }

    /// The integer value of a field.
    fn number(&self, field: i32) -> i32 {
        let s = &self.settings;
        match field {
            field::RGSS_VERSION => s.rgss_version,
            field::FULLSCREEN => flag(s.fullscreen),
            field::ANY_ALT_TOGGLE_FS => flag(s.any_alt_toggle_fs),
            field::DISPLAY_FPS => flag(s.display_fps),
            field::PRINT_FPS => flag(s.print_fps),
            field::ENABLE_RESET => flag(s.enable_reset),
            field::ENABLE_SETTINGS => flag(s.enable_settings),
            field::SYNC_TO_REFRESHRATE => flag(s.sync_to_refreshrate),
            field::JIT_ENABLED => flag(s.jit_enabled),
            field::JIT_VERBOSE_LEVEL => s.jit_verbose_level,
            field::JIT_MAX_CACHE => s.jit_max_cache,
            field::JIT_MIN_CALLS => s.jit_min_calls,
            field::YJIT_ENABLED => flag(s.yjit_enabled),
            field::USE_SCRIPT_NAMES => flag(s.use_script_names),
            field::EDITOR_DEBUG => flag(s.editor_debug),
            field::EDITOR_BATTLE_TEST => flag(s.editor_battle_test),
            _ => 0,
        }
    }

    /// Sets the integer value of a field; only the one the engine's start-up
    /// changes has an effect.
    fn set_number(&mut self, field: i32, value: i32) {
        if field == field::SYNC_TO_REFRESHRATE {
            self.settings.sync_to_refreshrate = value != 0;
        }
    }

    /// The text of a field, or "" for one this resolution does not pack.
    fn text(&self, field: i32) -> &CStr {
        match self.texts.get(&field) {
            Some(text) => text.as_c_str(),
            None => c"",
        }
    }

    /// Sets a text field; only the window's title is ever written.
    fn set_text(&mut self, field: i32, value: &[u8]) {
        if field != field::WINDOW_TITLE {
            return;
        }
        self.settings.window_title = value.to_vec();
        self.texts
            .insert(field, text_of(&self.settings.window_title));
    }

    /// How many items a list field has.
    fn count(&self, field: i32) -> usize {
        self.lists.get(&field).map_or(0, Vec::len)
    }

    /// One item of a list field.
    fn item(&self, field: i32, index: usize) -> Option<&CStr> {
        self.lists
            .get(&field)
            .and_then(|items| items.get(index))
            .map(CString::as_c_str)
    }
}

/// The bytes of a setting as a C string; an embedded NUL ends it, as a C++
/// `std::string::c_str()` would have.
fn text_of(bytes: &[u8]) -> CString {
    match CString::new(bytes) {
        Ok(text) => text,
        Err(error) => {
            let end = error.nul_position();
            CString::new(&bytes[..end]).unwrap_or_default()
        }
    }
}

/// The configuration the engine reads: the last resolution of the process.
static RESOLVED: std::sync::RwLock<Option<Resolution>> = std::sync::RwLock::new(None);

fn resolved() -> std::sync::RwLockReadGuard<'static, Option<Resolution>> {
    RESOLVED
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Runs `f` over the resolved configuration's settings, or answers `None`
/// before a load (and after a failed one).
pub(crate) fn with_settings<T>(f: impl FnOnce(&Settings) -> T) -> Option<T> {
    resolved()
        .as_ref()
        .map(|resolution| f(&resolution.settings))
}

/// The font knobs of the configuration last resolved: what the font registry
/// starts with (`SharedFontState`'s constructor read them from `Config`).
pub(crate) fn font_knobs() -> FontKnobs {
    with_settings(|s| FontKnobs {
        scale: s.font_scale,
        kerning: s.font_kerning,
        hinting: s.font_hinting,
        solid: s.solid_fonts.clone(),
        substitutions: s.font_subs.clone(),
    })
    .unwrap_or_default()
}

/// The configuration's font settings.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct FontKnobs {
    pub scale: f64,
    pub kerning: bool,
    pub hinting: i32,
    /// The families that draw solid (`solidFonts`), lowercased.
    pub solid: Vec<Bytes>,
    /// `fontSub` entries: "from>to".
    pub substitutions: Vec<Bytes>,
}

impl Default for FontKnobs {
    fn default() -> Self {
        Self {
            scale: 1.0,
            kerning: true,
            hinting: 0,
            solid: Vec::new(),
            substitutions: Vec::new(),
        }
    }
}

/// Records what the rest of the host reads from the configuration: the bitmap
/// store's knobs and the tilemaps' inset.
fn record_knobs(settings: &Settings) {
    let s = settings;
    *BITMAP_KNOBS
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = susanoo_ruby::bitmap::Knobs {
        enable_hires: s.enable_hires,
        texture_scaling_factor: s.texture_scaling_factor,
        font_kerning: s.font_kerning,
        font_outline_crop: s.font_outline_crop,
        font_height_reporting: s.font_height_reporting,
        bitmap_smooth_scaling: s.bitmap_smooth_scaling,
        bitmap_smooth_scaling_down: s.bitmap_smooth_scaling_down,
    };
    *FRAMEBUFFER_SCALING
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = s.framebuffer_scaling_factor;
}

/// The argv the engine was started with, as bytes.
///
/// # Safety
/// `argv` holds `argc` NUL-terminated strings, as `main` receives them.
unsafe fn argument_list(argc: c_int, argv: *const *const c_char) -> Vec<Bytes> {
    let Ok(count) = usize::try_from(argc) else {
        return Vec::new();
    };
    if argv.is_null() {
        return Vec::new();
    }
    (0..count)
        .map(|index| {
            // SAFETY: the caller promises `argc` strings.
            let arg = unsafe { *argv.add(index) };
            if arg.is_null() {
                Vec::new()
            } else {
                // SAFETY: each entry is a NUL-terminated string.
                unsafe { CStr::from_ptr(arg) }.to_bytes().to_vec()
            }
        })
        .collect()
}

/// `MkxpzHostConfig::load`: resolves the configuration and keeps it.
///
/// # Safety
/// The arguments are as the ABI declares them.
unsafe extern "C" fn c_load(
    _user: *mut c_void,
    argc: c_int,
    argv: *const *const c_char,
    features: u32,
) -> c_int {
    // Never unwind into C++: a panic is reported and the engine throws.
    let resolved = panic::catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: the caller passes argc strings, as main received them.
        let argv = unsafe { argument_list(argc, argv) };
        let (settings, messages, root) = resolve_with(&mut RealEnv, &argv, features);
        record_knobs(&settings);
        let failed = settings.game_folder_failed;
        let status = if failed {
            CONFIG_GAME_FOLDER_FAILED
        } else if root == 0 {
            CONFIG_FAILED
        } else {
            CONFIG_OK
        };
        let resolution = Resolution::new(settings, messages, root);
        *RESOLVED
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(resolution);
        status
    }));
    resolved.unwrap_or_else(|_| {
        crate::host::log("config: resolving the configuration panicked");
        CONFIG_FAILED
    })
}

/// `MkxpzHostConfig::number`.
unsafe extern "C" fn c_number(_user: *mut c_void, field: i32) -> i32 {
    match resolved().as_ref() {
        Some(resolution) => resolution.number(field),
        None => 0,
    }
}

/// `MkxpzHostConfig::setNumber`.
unsafe extern "C" fn c_set_number(_user: *mut c_void, field: i32, value: i32) {
    let _ = panic::catch_unwind(AssertUnwindSafe(|| {
        if let Some(resolution) = RESOLVED
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_mut()
        {
            resolution.set_number(field, value);
        }
    }));
}

/// `MkxpzHostConfig::text`.
unsafe extern "C" fn c_text(_user: *mut c_void, field: i32) -> *const c_char {
    // The pointer belongs to the resolution and outlives the lock.
    resolved()
        .as_ref()
        .map_or(ptr::null(), |resolution| resolution.text(field).as_ptr())
}

/// `MkxpzHostConfig::setText`.
///
/// # Safety
/// `value` is NULL or NUL-terminated.
unsafe extern "C" fn c_set_text(_user: *mut c_void, field: i32, value: *const c_char) {
    let text = if value.is_null() {
        Vec::new()
    } else {
        // SAFETY: forwarded precondition.
        unsafe { CStr::from_ptr(value) }.to_bytes().to_vec()
    };
    let _ = panic::catch_unwind(AssertUnwindSafe(|| {
        if let Some(resolution) = RESOLVED
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_mut()
        {
            resolution.set_text(field, &text);
        }
    }));
}

/// `MkxpzHostConfig::count`.
unsafe extern "C" fn c_count(_user: *mut c_void, field: i32) -> usize {
    resolved()
        .as_ref()
        .map_or(0, |resolution| resolution.count(field))
}

/// `MkxpzHostConfig::item`.
unsafe extern "C" fn c_item(_user: *mut c_void, field: i32, index: usize) -> *const c_char {
    resolved().as_ref().map_or(ptr::null(), |resolution| {
        resolution
            .item(field, index)
            .map_or(ptr::null(), |item| item.as_ptr())
    })
}

/// `MkxpzHostConfig::messageCount`.
unsafe extern "C" fn c_message_count(_user: *mut c_void) -> usize {
    resolved()
        .as_ref()
        .map_or(0, |resolution| resolution.messages.len())
}

/// `MkxpzHostConfig::message`.
unsafe extern "C" fn c_message(_user: *mut c_void, index: usize) -> *const c_char {
    resolved().as_ref().map_or(ptr::null(), |resolution| {
        resolution
            .messages
            .get(index)
            .map_or(ptr::null(), |message| message.as_c_str().as_ptr())
    })
}

/// `MkxpzHostConfig::raw`: an owned copy of the merged options.
unsafe extern "C" fn c_raw(_user: *mut c_void) -> u64 {
    panic::catch_unwind(AssertUnwindSafe(|| {
        resolved().as_ref().map_or(0, |resolution| {
            if resolution.root == 0 {
                0
            } else {
                store::duplicate(resolution.root)
            }
        })
    }))
    .unwrap_or(0)
}

/// The merged options as an owned handle (`CFG.to_hash`), the same copy
/// `MkxpzHostConfig::raw` answers the engine.
pub(crate) fn raw_settings() -> u64 {
    // SAFETY: the entry takes no pointer.
    unsafe { c_raw(ptr::null_mut()) }
}

/// One member of the merged options as an owned handle (`CFG[name]`), or 0 when
/// the options are not an object or have no such member. The C++ bound leaked
/// the copy `rawSettings` made; this one releases it.
pub(crate) fn raw_setting(name: &str) -> u64 {
    let raw = raw_settings();
    if raw == 0 {
        return 0;
    }
    let member = if store::is_object(raw) {
        store::member(raw, name)
    } else {
        0
    };
    let copy = if member == 0 {
        0
    } else {
        store::duplicate(member)
    };
    store::release(raw);
    copy
}

/// `MkxpzHostConfig::error`: why the last load failed.
unsafe extern "C" fn c_error(_user: *mut c_void) -> *const c_char {
    c"The host could not resolve the configuration".as_ptr()
}
#[cfg(test)]
#[path = "config_host_tests.rs"]
mod tests;
