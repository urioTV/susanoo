//! The engine's hook for Ruby classes written in Rust and for the Ruby VM
//! (`MkxpzHostRuby` in the old host ABI): crates/susanoo-ruby defines the
//! classes and owns the VM's lifecycle, on the engine's game thread.
//!
//! `runVm` is the entry the engine calls once, from `ScriptBinding::execute`.
//! It does what `binding/ruby-bootstrap.cpp`'s `mriBindingExecute` and
//! `mriBindingInit` did, in the same order: `susanoo_ruby::vm::start` brings the
//! VM up (`ruby_sysinit`, the stack marker, `ruby_init`, `ruby_options` with
//! the JIT flags, the UTF-8 default encodings, `ARGV`, `$:`), then the
//! exception classes, the value classes, `Font`, `Bitmap` and every class of
//! the crate are defined, then the script runner runs
//! (`susanoo_ruby::runner`), then the VM is cleaned up and the engine's
//! acknowledgement (`RGSSThreadData::rqTermAck`) is called after it.
//!
//! `valueDataType` answers the `rb_data_type_t` of one value class (`Font`,
//! `Bitmap` and `Viewport` included) and `exception` the class of an
//! `RbException` index, which the script loop compares `$!` against to tell the
//! engine's `Reset` from a game's exception: the engine's exception classes
//! were its `RbData`'s (`binding-util.h`), they are
//! `susanoo_ruby::exceptions`' now. `runPostloadScripts` is the runner's
//! postload loop, which `rgss_main` reaches through the engine's own table.
//!
//! Terminate and Reset stay the C++ `Exception` the engine throws (a
//! `longjmp`): no Rust frame may sit between the throw and its handler.

use std::ffi::{CStr, CString, c_char, c_double, c_int, c_void};
use std::panic::{self, AssertUnwindSafe};
use std::ptr;

/// `MkxpzRunnerScripts` from the old host ABI: the configuration the runner
/// needs, as the engine's `Config` has it. Every string belongs to the engine
/// and is valid for the call, so the runner copies what it keeps.
#[repr(C)]
pub struct RunnerScripts {
    pub script_pack: *const c_char,
    pub custom_script: *const c_char,
    pub use_script_names: c_int,
    pub preload_scripts: *const *const c_char,
    pub preload_count: usize,
    pub postload_scripts: *const *const c_char,
    pub postload_count: usize,
}

/// `int32_t (*terminateRequested)(void)`: `RGSSThreadData::rqTerm`, nonzero
/// when the host asked the game to stop.
pub type TerminateRequested = unsafe extern "C" fn() -> c_int;

/// `void (*acknowledge)(void)`: `RGSSThreadData::rqTermAck.set()`, called once
/// after `ruby_cleanup` on every path (a VM that could not start included).
pub type Acknowledge = unsafe extern "C" fn();

/// The VM's configuration: what the engine's `Config` said about the VM's
/// command line and the script run that follows it. The host's start-up
/// (`startup_host.rs`) builds it from the configuration it resolved, and every
/// string lives for the call.
#[repr(C)]
pub struct VmConfig {
    pub jit_enabled: c_int,
    pub jit_verbose_level: c_int,
    pub jit_max_cache: c_int,
    pub jit_min_calls: c_int,
    pub yjit_enabled: c_int,
    pub launch_args: *const *const c_char,
    pub launch_arg_count: usize,
    pub ruby_loadpaths: *const *const c_char,
    pub ruby_loadpath_count: usize,
    pub current_directory: *const c_char,
    pub scripts: *const RunnerScripts,
    pub terminate_requested: Option<TerminateRequested>,
}

/// `MkxpzHostRuby` from the old host ABI.
#[repr(C)]
pub struct HostRuby {
    pub user: *mut c_void,
    pub value_data_type: unsafe extern "C" fn(c_int) -> *const c_void,
    pub exception: unsafe extern "C" fn(c_int) -> usize,
    pub run_postload_scripts:
        unsafe extern "C" fn(*mut c_void, *const RunnerScripts, Option<TerminateRequested>),
}

// SAFETY: function pointers and a null user pointer.
unsafe impl Sync for HostRuby {}

/// The table handed to the engine.
pub static HOST_RUBY: HostRuby = HostRuby {
    user: std::ptr::null_mut(),
    value_data_type,
    exception,
    run_postload_scripts,
};

/// The engine's `MkxpzEngineRuby`: its RGSS version, the one answer only the
/// engine can give (`susanoo_ruby::engine::EngineRuby`). The table was the
/// engine's C++ (`mkxpz_engine_ruby`); it is this crate's now.
static ENGINE: susanoo_ruby::engine::EngineRuby = susanoo_ruby::engine::EngineRuby {
    rgss_version: engine_rgss_version,
};

/// Hands the engine's own Ruby tables to `crates/susanoo-ruby`. Called once,
/// before the engine starts its Ruby classes (`ruby_tables::install`).
///
/// What the tables are: the engine's modules (`System`, `CFG`, the `Kernel`
/// methods it adds, `module RPG`), the host's file/HTTP/JSON tables the wave-7
/// classes read, and the RGSS version. They were `binding/ruby-bootstrap.cpp`'s
/// last contents — three `MkxpzEngineRuby*` tables the app read out of the
/// engine's library — and the file is gone with them.
///
/// Nothing here raises: an entry that can fail answers a `MkxpzRubyFailure`
/// (the engine's `Exception::Type` and the message) and `crates/susanoo-ruby`
/// raises it. The C++ `scriptBinding->terminate`/`reset`, which were a Ruby
/// `longjmp`, are a `SystemExit`/`Reset` value in that failure now, so no Ruby
/// `longjmp` crosses a Rust frame at all.
pub fn install() {
    susanoo_ruby::engine::install(&ENGINE);
    susanoo_ruby::engine_module::install(&ENGINE_MODULE);
    susanoo_ruby::host::install(&ENGINE_HOST);
}

/// The VM running on this thread, when the engine asks (it makes every call of
/// this module from the game thread, inside Ruby).
fn ruby() -> Result<magnus::Ruby, String> {
    magnus::Ruby::get().map_err(|error| format!("no Ruby VM here: {error}"))
}

/// Runs `body` under a panic guard: the engine calls these through a C ABI, so
/// nothing may unwind out of them.
fn guarded(what: &str, body: impl FnOnce() -> Result<(), String>) {
    match panic::catch_unwind(AssertUnwindSafe(body)) {
        Ok(Ok(())) => crate::host::log(what),
        Ok(Err(error)) => crate::host::log(&format!("{what} failed: {error}")),
        Err(_) => crate::host::log(&format!("{what} panicked")),
    }
}

/// `exception`: the class of an `RbException` index, which the script loop
/// compares `$!` against to tell the engine's `Reset` from a game's exception.
/// A Ruby `VALUE`, which is `uintptr_t` (the engine's `MkxpzRubyValue`).
unsafe extern "C" fn exception(which: c_int) -> usize {
    susanoo_ruby::exceptions::raw(which) as usize
}

/// `valueDataType`: the `rb_data_type_t` of one of the four value classes (or of
/// `Font`, `MKXPZ_RUBY_FONT`), for the engine's binding. NULL for a number no
/// class answers to.
unsafe extern "C" fn value_data_type(kind: c_int) -> *const c_void {
    if kind == susanoo_ruby::engine::FONT {
        return susanoo_ruby::font::data_type().cast();
    }
    if kind == susanoo_ruby::engine::BITMAP {
        return susanoo_ruby::bitmap::data_type().cast();
    }
    if kind == susanoo_ruby::engine::VIEWPORT {
        return susanoo_ruby::viewport::data_type().cast();
    }
    let Some(kind) = susanoo_ruby::engine::Kind::from_index(kind) else {
        return std::ptr::null();
    };
    susanoo_ruby::typed::data_type(kind).as_ptr().cast()
}

/// One of the engine's strings, copied: it belongs to the engine's `Config` and
/// is valid only for the call.
unsafe fn engine_text(text: *const c_char) -> Vec<u8> {
    if text.is_null() {
        return Vec::new();
    }
    // SAFETY: the caller promises a NUL-terminated string valid for the call.
    unsafe { CStr::from_ptr(text) }.to_bytes().to_vec()
}

/// A `const char *const *` list of `count` engine strings, in order.
unsafe fn engine_texts(items: *const *const c_char, count: usize) -> Vec<Vec<u8>> {
    if items.is_null() || count == 0 {
        return Vec::new();
    }
    (0..count)
        .map(|index| unsafe { engine_text(*items.add(index)) })
        .collect()
}

/// The `MkxpzRunnerScripts` the engine passed, as the runner's owned copy. The
/// engine's strings belong to its `Config` and are valid for the call; none of
/// them is kept.
unsafe fn copy_runner_scripts(
    scripts: *const RunnerScripts,
) -> Option<susanoo_ruby::runner::Scripts> {
    let scripts = unsafe { scripts.as_ref() }?;
    Some(susanoo_ruby::runner::Scripts {
        script_pack: unsafe { engine_text(scripts.script_pack) },
        custom_script: unsafe { engine_text(scripts.custom_script) },
        use_script_names: scripts.use_script_names != 0,
        preload_scripts: unsafe { engine_texts(scripts.preload_scripts, scripts.preload_count) },
        postload_scripts: unsafe { engine_texts(scripts.postload_scripts, scripts.postload_count) },
    })
}

/// The stop request the engine passed, as the runner's predicate.
fn terminated_by(terminate: Option<TerminateRequested>) -> impl Fn() -> bool {
    move || terminate.is_some_and(|terminate| unsafe { terminate() } != 0)
}

/// The VM configuration as the owned copy the VM and the runner use, so nothing
/// names the engine's memory once the call is under way.
pub(crate) struct VmCall {
    options: susanoo_ruby::vm::Options,
    scripts: Option<susanoo_ruby::runner::Scripts>,
    terminate: Option<TerminateRequested>,
}

unsafe fn copy_vm_config(config: *const VmConfig) -> Option<VmCall> {
    let config = unsafe { config.as_ref() }?;
    let current_directory = if config.current_directory.is_null() {
        None
    } else {
        Some(unsafe { engine_text(config.current_directory) })
    };
    Some(VmCall {
        options: susanoo_ruby::vm::Options {
            jit: susanoo_ruby::vm::Jit {
                enabled: config.jit_enabled != 0,
                verbose_level: config.jit_verbose_level,
                max_cache: config.jit_max_cache,
                min_calls: config.jit_min_calls,
            },
            yjit: config.yjit_enabled != 0,
            launch_args: unsafe { engine_texts(config.launch_args, config.launch_arg_count) },
            load_paths: unsafe { engine_texts(config.ruby_loadpaths, config.ruby_loadpath_count) },
            current_directory,
        },
        scripts: unsafe { copy_runner_scripts(config.scripts) },
        terminate: config.terminate_requested,
    })
}

/// `runVm`: the VM's whole lifecycle, on the game thread. `vm::start` brings the
/// VM up; the classes are defined in the C++ `mriBindingInit`'s order; the
/// runner runs the game's scripts; `Vm::finish` cleans the VM up. The guard's
/// drop cleans up on every error path too, so `acknowledge` (called by the
/// caller after this returns) can never run before `ruby_cleanup`. The host's
/// start-up calls it through [`run_vm_now`]; no C++ does any more.
unsafe fn run_vm_inner(config: *const VmConfig) -> Result<(), String> {
    // SAFETY: the caller's contract.
    let (vm, call) = unsafe { start_vm(config) }?;
    run_scripts(vm.ruby(), &call)?;
    vm.finish();
    crate::host::log("ruby: the VM finished");
    Ok(())
}

/// The VM's start: up, the classes defined, the companion's hook installed.
/// The scripts are the second half ([`run_scripts`]); a host that steps the
/// game frame by frame (the WASI guest) runs them on a fiber of their own.
pub(crate) unsafe fn start_vm(
    config: *const VmConfig,
) -> Result<(susanoo_ruby::vm::Vm, VmCall), String> {
    // SAFETY: the engine keeps the config and its strings alive for the call.
    let call = unsafe { copy_vm_config(config) }.ok_or("the engine passed no VM configuration")?;
    let engine = &ENGINE;
    let vm = susanoo_ruby::vm::Vm::start(&call.options)?;
    crate::host::log("ruby: the VM is up");
    {
        let ruby = vm.ruby();
        susanoo_ruby::define_exceptions(ruby, engine)
            .map_err(|error| format!("the exception classes: {error}"))?;
        crate::host::log("ruby: the exception classes from Rust defined");
        susanoo_ruby::define_values(ruby).map_err(|error| format!("the value classes: {error}"))?;
        crate::host::log("ruby: the value classes from Rust defined");
        susanoo_ruby::define_font(ruby, engine)
            .map_err(|error| format!("the Font class: {error}"))?;
        crate::host::log("ruby: the Font class from Rust defined");
        susanoo_ruby::define_bitmap(ruby, engine)
            .map_err(|error| format!("the Bitmap class: {error}"))?;
        crate::host::log("ruby: the Bitmap class from Rust defined");
        susanoo_ruby::define(ruby, engine).map_err(|error| format!("the classes: {error}"))?;
        crate::host::log("ruby: classes from Rust defined");
        // The second screen's data: installed before the game's own scripts, so the
        // hook is in place when their loop starts (a game need not call `rgss_main`).
        // It reads `$Trainer` only later, when the game has made one.
        if let Err(error) = crate::companion::install(ruby) {
            crate::host::log(&format!("companion: not installed: {error}"));
        }
    }
    Ok((vm, call))
}

/// The game's scripts, through the runner.
pub(crate) fn run_scripts(ruby: &magnus::Ruby, call: &VmCall) -> Result<(), String> {
    if let Some(scripts) = &call.scripts {
        susanoo_ruby::runner::run(ruby, scripts, &terminated_by(call.terminate))
            .map_err(|error| format!("the script runner: {error}"))?;
        crate::host::log("ruby: the script runner");
    }
    Ok(())
}

/// `runVm`: starts, defines, runs and cleans the VM up, then acknowledges the
/// run's stop request. Called once, on the game thread. A panic is caught here
/// (never unwinds into C++), the VM cleaned up by `run_vm_inner`'s guard, and
/// the acknowledgement still made: the RGSS thread must never be left waiting
/// for a VM that died.
unsafe extern "C" fn run_vm(
    _user: *mut c_void,
    config: *const VmConfig,
    acknowledge: Option<Acknowledge>,
) -> c_int {
    let result = panic::catch_unwind(AssertUnwindSafe(|| unsafe { run_vm_inner(config) }));
    let status = match &result {
        Ok(Ok(())) => 0,
        Ok(Err(error)) => {
            crate::host::log(&format!("ruby: the VM failed: {error}"));
            1
        }
        Err(_) => {
            crate::host::log("ruby: the VM panicked");
            1
        }
    };
    if let Some(acknowledge) = acknowledge {
        // SAFETY: the start-up's own acknowledgement, which sets the run's ack
        // flag and touches no engine object.
        unsafe { acknowledge() };
    }
    status
}

/// `runVm`, performed by the host's start-up (`startup_host.rs`) instead of the
/// engine's C++ bootstrap: the VM's whole lifecycle on the game thread, with
/// the configuration the start-up built. Answers 0 on a normal end.
pub(crate) fn run_vm_now(config: &VmConfig, acknowledge: Option<Acknowledge>) -> c_int {
    // SAFETY: `config` and its strings live for the call; the start-up owns it.
    unsafe { run_vm(std::ptr::null_mut(), config, acknowledge) }
}

/// `runPostloadScripts`: the configuration's postload scripts, before
/// `rgss_main`'s block. The engine's own `rgss_main` entry calls this.
unsafe extern "C" fn run_postload_scripts(
    _user: *mut c_void,
    scripts: *const RunnerScripts,
    terminate: Option<TerminateRequested>,
) {
    guarded("ruby: the postload scripts", || {
        let ruby = ruby()?;
        // SAFETY: as in `copy_vm_config`.
        let scripts = unsafe { copy_runner_scripts(scripts) }
            .ok_or("the engine passed no runner configuration")?;
        susanoo_ruby::runner::run_postload(&ruby, &scripts, &terminated_by(terminate))
            .map_err(|error| error.to_string())
    });
}

// --- the engine's own modules and the host's tables ------------------------
//
// What `binding/ruby-bootstrap.cpp` defined last: `MkxpzEngineRubyModule` (the
// calls the Rust `System`/`CFG`/`Kernel`/`module RPG` surface makes into the
// engine) and `MkxpzEngineRubyHost` (the host's file, HTTP and JSON tables the
// wave-7 classes read, plus the engine's game-file open). Both were C++
// functions over the host's own state, which is this crate's: they are plain
// Rust now, and the C headers that declared them (`susanoo-host-ruby-module.h`,
// `susanoo-host-ruby-host.h`, `susanoo-host-ruby-graphics.h`) are deleted.
//
// The rules the header stated still hold, because `crates/susanoo-ruby` reads
// these shapes: no entry raises, an owned string is released with `free_string`,
// and an owned JSON handle with `MkxpzHostJson::release`.

/// `MKXPZ_VERSION "/" MKXPZ_GIT_HASH`: `System::VERSION`, which `build.rs` bakes
/// in from the engine's own version and commit.
const VERSION_TEXT: &str = concat!(
    env!("SUSANOO_ENGINE_VERSION"),
    "/",
    env!("SUSANOO_GIT_HASH")
);

/// The `module RPG` sources, one per RGSS version: the C++ embedded them as
/// `module_rpg*.rb.xxd` arrays (`binding/`), they are the Ruby files themselves
/// here (`assets/rpg/`).
static RPG_1: &[u8] = include_bytes!("../assets/rpg/module_rpg1.rb");
static RPG_2: &[u8] = include_bytes!("../assets/rpg/module_rpg2.rb");
static RPG_3: &[u8] = include_bytes!("../assets/rpg/module_rpg3.rb");

/// The version string's C form, made once (the engine's `version` entry answers
/// a `const char *` that stays valid).
static VERSION: std::sync::OnceLock<CString> = std::sync::OnceLock::new();

fn version_text() -> *const c_char {
    VERSION
        .get_or_init(|| CString::new(VERSION_TEXT).unwrap_or_default())
        .as_ptr()
}

/// The text a `char *` names, or `""` for NULL: the C++ read these as C strings,
/// so an interior NUL cut them.
///
/// # Safety
/// `text` must be NULL or NUL-terminated.
unsafe fn text_arg(text: *const c_char) -> String {
    if text.is_null() {
        return String::new();
    }
    // SAFETY: the caller's contract.
    unsafe { CStr::from_ptr(text) }
        .to_string_lossy()
        .into_owned()
}

/// An owned C string for a table's `char *` answer, released with `free_string`.
/// A string with an interior NUL is cut at it, as `copyText` did.
fn owned_text(text: &str) -> *mut c_char {
    owned_bytes(text.as_bytes())
}

/// The same for bytes from the configuration (game titles are not always UTF-8).
fn owned_bytes(bytes: &[u8]) -> *mut c_char {
    let end = bytes
        .iter()
        .position(|byte| *byte == 0)
        .unwrap_or(bytes.len());
    CString::new(bytes[..end].to_vec())
        .map(CString::into_raw)
        .unwrap_or(ptr::null_mut())
}

/// One value of the engine's configuration (`config_host.rs`), which is where
/// the C++ `Config` fields came from.
fn settings<T>(f: impl FnOnce(&crate::config_host::Settings) -> T) -> Option<T> {
    crate::config_host::with_settings(f)
}

/// The RGSS version the run resolved (1, 2 or 3), 0 before the configuration is
/// read (as `SharedState::rgssVersion` was).
pub(crate) fn rgss_version() -> i32 {
    settings(|settings| settings.rgss_version).unwrap_or(0)
}

/// `FileSystem::normalize` of a name: the host's path rules (`filesystemImpl`),
/// with the C++'s fallback of a path whose separators are already the engine's.
fn normalize_path(path: &str, absolute: bool) -> String {
    crate::fs_host::normalized(path, absolute).unwrap_or_else(|| path.replace('\\', "/"))
}

/// `SharedState::checkShutdown`: the host's decision for the frame, the
/// acknowledgement and what the script's termination was. `Some` is the message
/// the engine's `SystemExit` carried (the binding's own single space) — the C++
/// `throw Exception(SystemExit, " ")` is this value now, and the caller raises
/// it.
pub(crate) fn check_shutdown() -> Option<String> {
    let terminate = crate::graphics_engine::run_flag(crate::sync_host::flag::TERM);
    if crate::shared_host::decide(terminate, false) & crate::shared_host::TERMINATE == 0 {
        return None;
    }
    crate::graphics_engine::set_run_flag(crate::sync_host::flag::TERM_ACK, true);
    Some(" ".to_string())
}

/// `SharedState::checkReset`, as above: F12 asks for a reset of the script.
pub(crate) fn check_reset() -> bool {
    let reset = crate::graphics_engine::run_flag(crate::sync_host::flag::RESET);
    if crate::shared_host::decide(false, reset) & crate::shared_host::RESET == 0 {
        return false;
    }
    crate::graphics_engine::set_run_flag(crate::sync_host::flag::RESET, false);
    true
}

/// `EventThread::showMessageBox`: the box is the host's loop's, and the repaint
/// that keeps the picture alive while it is up is the graphics engine's.
///
/// The wait ends when the box is dismissed (`window::message_box_done`, which
/// the activity's `OnDismissListener` sets) — that is the platform flag the C++
/// passed in as `msgBoxDone`. Ending only on shutdown is what made OK on the
/// error dialog leave a black picture with the pad over it: the engine kept
/// repainting a screen nobody owned, with no way back to the library.
///
/// The C++ called `scriptBinding->terminate`/`reset` when the repaint answered a
/// stop and caught its own `throw`; the graphics engine has already decided and
/// acknowledged both by the time it answers, so there is nothing left to raise
/// here. A failure is the engine's message box, which reports nothing back.
#[cfg(target_os = "wasi")]
pub(crate) fn show_message_box(body: &str) {
    // There is no UI thread in the guest to dismiss a synchronous native
    // dialog. Preserve the message in the host logs without parking the VM.
    crate::host::log(body);
}

#[cfg(not(target_os = "wasi"))]
pub(crate) fn show_message_box(body: &str) {
    let Some((_sync, event)) = crate::engine::current_run() else {
        return;
    };
    /* mkxp has already been asked to quit.
     * Don't break things if the window wants to close */
    if crate::graphics_engine::run_flag(crate::sync_host::flag::TERM) {
        return;
    }
    // A box the engine raises before it has drawn a frame is why the start-up
    // failed, and it is the line the library shows once the player is back.
    // Kept here, where the text is whole: the request carries the box's text
    // cut to the event's 31 bytes, which is what the dialog shows.
    if !crate::window::game_frame_seen() {
        crate::startup_progress::set_failure(body);
    }
    // Armed before the window's loop is asked for the box: the loop shows it
    // asynchronously, and the wait below must not find it already "dismissed".
    crate::window::message_box_begin();
    crate::event_loop::send_request_text(
        event,
        crate::event_loop::request::MESSAGE_BOX,
        0,
        0,
        body,
    );
    match crate::graphics_engine::repaint(crate::window::message_box_done, true) {
        Ok(())
        | Err(crate::graphics_engine::End::Terminate)
        | Err(crate::graphics_engine::End::Reset) => {}
        Err(crate::graphics_engine::End::Failure(failure)) => {
            crate::host::log(&format!("message box: {}", failure.message))
        }
    }
    /* Prevent endless loops */
    crate::devices::reset_hook();
}

/* ---- MkxpzEngineRubyModule ------------------------------------------------ */

unsafe extern "C" fn engine_rgss_version() -> c_int {
    rgss_version()
}

/// `MkxpzEngineRubyModule::run_time`: the *game's* clock in seconds — the one
/// `System.delta` and `System.uptime` answer, scaled by fast-forward
/// (`shared_host::game_time`). The host's own clock is `shared_host::run_time`.
unsafe extern "C" fn module_run_time() -> c_double {
    crate::shared_host::game_time()
}

unsafe extern "C" fn module_version() -> *const c_char {
    version_text()
}

/// `MKXPZ_PLATFORM_*`: the platform the engine was built for. This engine is
/// built for Linux and Android (`__linux__`) and for the BSDs; the macOS build
/// is the only other one meson makes.
const PLATFORM_LINUX: i32 = 2;
const PLATFORM_MACOS: i32 = 1;
const PLATFORM_BSD: i32 = 3;

fn platform() -> i32 {
    if cfg!(target_os = "macos") {
        PLATFORM_MACOS
    } else if cfg!(any(
        target_os = "freebsd",
        target_os = "netbsd",
        target_os = "openbsd",
        target_os = "dragonfly"
    )) {
        PLATFORM_BSD
    } else {
        PLATFORM_LINUX
    }
}

/// `systemImpl::WineHostType`: Windows, Linux, Mac, Bsd.
fn real_host_type() -> i32 {
    match platform() {
        PLATFORM_MACOS => 2,
        PLATFORM_BSD => 3,
        _ => 1,
    }
}

unsafe extern "C" fn module_platform() -> c_int {
    platform()
}

/// Wine is probed through ntdll on Windows hosts only, and the engine is never
/// built for Windows (`systemImpl::isWine`).
unsafe extern "C" fn module_is_wine() -> c_int {
    0
}

/// Rosetta is a macOS translation layer this engine is not built for.
unsafe extern "C" fn module_is_rosetta() -> c_int {
    0
}

unsafe extern "C" fn module_real_host_type() -> c_int {
    real_host_type()
}

unsafe extern "C" fn module_system_language() -> *mut c_char {
    crate::system_host::language_now()
}

unsafe extern "C" fn module_user_name() -> *mut c_char {
    crate::system_host::user_name_now()
}

unsafe extern "C" fn module_cpu_count() -> c_int {
    crate::system_host::cpu_count_now()
}

unsafe extern "C" fn module_system_ram() -> c_int {
    crate::system_host::ram_now()
}

unsafe extern "C" fn module_power(
    discharging: *mut c_int,
    percent: *mut c_int,
    seconds: *mut c_int,
) {
    let (now_discharging, now_percent, now_seconds) = crate::system_host::power_now();
    // SAFETY: the Ruby side passes three writable ints (or nulls).
    unsafe {
        if !discharging.is_null() {
            *discharging = c_int::from(now_discharging);
        }
        if !percent.is_null() {
            *percent = now_percent;
        }
        if !seconds.is_null() {
            *seconds = now_seconds;
        }
    }
}

unsafe extern "C" fn module_game_title() -> *mut c_char {
    owned_bytes(&settings(|settings| settings.game_title.clone()).unwrap_or_default())
}

unsafe extern "C" fn module_window_title() -> *mut c_char {
    owned_bytes(&settings(|settings| settings.window_title.clone()).unwrap_or_default())
}

unsafe extern "C" fn module_user_conf_path() -> *mut c_char {
    owned_bytes(&settings(|settings| settings.user_conf_path.clone()).unwrap_or_default())
}

unsafe extern "C" fn module_editor_flags(debug: *mut c_int, battle_test: *mut c_int) {
    let (now_debug, now_battle_test) =
        settings(|settings| (settings.editor_debug, settings.editor_battle_test))
            .unwrap_or((false, false));
    // SAFETY: the Ruby side passes two writable ints (or nulls).
    unsafe {
        if !debug.is_null() {
            *debug = c_int::from(now_debug);
        }
        if !battle_test.is_null() {
            *battle_test = c_int::from(now_battle_test);
        }
    }
}

unsafe extern "C" fn module_raw_settings() -> u64 {
    crate::config_host::raw_settings()
}

unsafe extern "C" fn module_raw_setting(name: *const c_char) -> u64 {
    // SAFETY: the name is NULL or NUL-terminated.
    let name = unsafe { text_arg(name) };
    crate::config_host::raw_setting(&name)
}

unsafe extern "C" fn module_data_directory() -> *mut c_char {
    let path =
        settings(|settings| String::from_utf8_lossy(&settings.custom_data_path).into_owned())
            .unwrap_or_default();
    let name = if path.is_empty() {
        ".".to_string()
    } else {
        path
    };
    owned_text(&normalize_path(&name, true))
}

unsafe extern "C" fn module_file_exists(name: *const c_char) -> c_int {
    // SAFETY: the name is NULL or NUL-terminated.
    let path = normalize_path(&unsafe { text_arg(name) }, false);
    c_int::from(crate::vfs_host::stat_now(&path) > 0)
}

/// Upstream answered with the mixed-case path its path cache knew; the cache is
/// the host's now and has no such query, so the name comes back as it came.
unsafe extern "C" fn module_desensitize(name: *const c_char) -> *mut c_char {
    // SAFETY: the name is NULL or NUL-terminated.
    owned_text(&unsafe { text_arg(name) })
}

unsafe extern "C" fn module_mount(
    path: *const c_char,
    point: *const c_char,
    reload: c_int,
    failure: *mut susanoo_ruby::engine_module::RubyFailure,
) {
    if failure.is_null() {
        return;
    }
    // SAFETY: the two names are NULL or NUL-terminated.
    let path = unsafe { text_arg(path) };
    let point = if point.is_null() {
        None
    } else {
        // SAFETY: as above.
        Some(unsafe { text_arg(point) })
    };
    let error = crate::shared_host::mount_now(&path, point.as_deref(), reload != 0);
    if error == 0 {
        return;
    }
    // SAFETY: the caller passes a writable failure struct (checked above).
    unsafe {
        *failure = susanoo_ruby::engine_module::RubyFailure::raised(
            susanoo_ruby::exceptions::ENGINE_PHYSFS_ERROR,
            format!(
                "Failed to mount {path} ({})",
                crate::vfs_host::error_text(error)
            ),
        )
    };
}

unsafe extern "C" fn module_unmount(
    path: *const c_char,
    reload: c_int,
    failure: *mut susanoo_ruby::engine_module::RubyFailure,
) {
    if failure.is_null() {
        return;
    }
    // SAFETY: the name is NULL or NUL-terminated.
    let path = unsafe { text_arg(path) };
    let error = crate::shared_host::unmount_now(&path, reload != 0);
    if error == 0 {
        return;
    }
    // SAFETY: as above.
    unsafe {
        *failure = susanoo_ruby::engine_module::RubyFailure::raised(
            susanoo_ruby::exceptions::ENGINE_PHYSFS_ERROR,
            format!(
                "Failed to unmount {path} ({})",
                crate::vfs_host::error_text(error)
            ),
        )
    };
}

unsafe extern "C" fn module_reload_path_cache() {
    crate::shared_host::reload_cache_now();
}

unsafe extern "C" fn module_set_default_font_family(family: *const c_char) {
    // SAFETY: the family is NULL or NUL-terminated.
    let family = unsafe { text_arg(family) };
    crate::font_host::set_default_family(&family);
}

unsafe extern "C" fn module_request_window_rename(title: *const c_char) {
    let Some((_sync, event)) = crate::engine::current_run() else {
        return;
    };
    // SAFETY: the title is NULL or NUL-terminated.
    crate::event_loop::send_request_text(
        event,
        crate::event_loop::request::WIN_RENAME,
        0,
        0,
        &unsafe { text_arg(title) },
    );
}

unsafe extern "C" fn module_request_settings_menu() {
    let Some((_sync, event)) = crate::engine::current_run() else {
        return;
    };
    crate::event_loop::send_request(event, crate::event_loop::request::SETTINGS, 0, 0);
}

unsafe extern "C" fn module_show_message_box(text: *const c_char) {
    // SAFETY: the text is NULL or NUL-terminated.
    show_message_box(&unsafe { text_arg(text) });
}

unsafe extern "C" fn module_check_shutdown(failure: *mut susanoo_ruby::engine_module::RubyFailure) {
    if failure.is_null() {
        return;
    }
    let raised = match check_shutdown() {
        Some(message) => susanoo_ruby::engine_module::RubyFailure::raised(
            susanoo_ruby::exceptions::ENGINE_SYSTEM_EXIT,
            message,
        ),
        None => susanoo_ruby::engine_module::RubyFailure::none(),
    };
    // SAFETY: the caller passes a writable failure struct (checked above).
    unsafe { *failure = raised };
}

unsafe extern "C" fn module_check_reset(failure: *mut susanoo_ruby::engine_module::RubyFailure) {
    if failure.is_null() {
        return;
    }
    let raised = if check_reset() {
        susanoo_ruby::engine_module::RubyFailure::raised(
            susanoo_ruby::exceptions::ENGINE_RESET,
            " ",
        )
    } else {
        susanoo_ruby::engine_module::RubyFailure::none()
    };
    // SAFETY: as above.
    unsafe { *failure = raised };
}

/// `Graphics.update`, which `rgss_stop` loops on: the graphics engine's frame,
/// and a stop or a failure answered as the exception it was.
unsafe extern "C" fn module_graphics_update(
    failure: *mut susanoo_ruby::engine_module::RubyFailure,
) {
    if failure.is_null() {
        return;
    }
    let raised = match panic::catch_unwind(AssertUnwindSafe(crate::graphics_engine::ruby_update)) {
        Ok(Ok(())) => susanoo_ruby::engine_module::RubyFailure::none(),
        Ok(Err(end)) => crate::graphics_engine::ruby_failure(end),
        Err(_) => susanoo_ruby::engine_module::RubyFailure::raised(
            susanoo_ruby::exceptions::ENGINE_MKXP_ERROR,
            "the graphics host panicked",
        ),
    };
    // SAFETY: as above.
    unsafe { *failure = raised };
}

/// The script runner's configuration, as `Settings` has it: the postload list
/// `rgss_main` runs before its block.
fn configured_scripts() -> Result<susanoo_ruby::runner::Scripts, String> {
    settings(|settings| susanoo_ruby::runner::Scripts {
        script_pack: settings.game_scripts.clone(),
        custom_script: settings.custom_script.clone(),
        use_script_names: settings.use_script_names,
        preload_scripts: settings.preload_scripts.clone(),
        postload_scripts: settings.postload_scripts.clone(),
    })
    .ok_or_else(|| "the configuration is not resolved".to_string())
}

/// `runPostloadScripts`: the configuration's postload scripts, before
/// `rgss_main`'s block. The loop is the runner's (`runner.rs`).
unsafe extern "C" fn module_run_postload_scripts() {
    guarded("ruby: the postload scripts", || {
        let ruby = ruby()?;
        let scripts = configured_scripts()?;
        let terminated = || crate::graphics_engine::run_flag(crate::sync_host::flag::TERM);
        susanoo_ruby::runner::run_postload(&ruby, &scripts, &terminated)
            .map_err(|error| error.to_string())
    });
}

unsafe extern "C" fn module_rpg_module(length: *mut usize) -> *const c_char {
    let source = match rgss_version() {
        1 => RPG_1,
        2 => RPG_2,
        _ => RPG_3,
    };
    if !length.is_null() {
        // SAFETY: the Ruby side passes a writable length.
        unsafe { *length = source.len() };
    }
    source.as_ptr().cast()
}

/// `Debug() << text`: the text, a space and a newline. On Android that is
/// logcat (`__android_log_write`), everywhere else stderr — where the engine's
/// `Debug` wrote.
fn engine_debug(text: &str) {
    #[cfg(target_os = "android")]
    crate::host::log(&format!("{text} "));
    #[cfg(not(target_os = "android"))]
    eprintln!("{text} ");
}

unsafe extern "C" fn module_debug(text: *const c_char) {
    // SAFETY: the text is NULL or NUL-terminated.
    let text = unsafe { text_arg(text) };
    engine_debug(&text);
}

unsafe extern "C" fn module_csv() -> *const c_void {
    &crate::csv_host::HOST_CSV as *const _ as *const c_void
}

unsafe extern "C" fn module_encoding() -> *const c_void {
    &crate::encoding::HOST_ENCODING as *const _ as *const c_void
}

unsafe extern "C" fn module_json() -> *const c_void {
    &crate::json_host::HOST_JSON as *const _ as *const c_void
}

/// Frees a string one of these entries returned (the C++ `freeSale` of a
/// `copyText`ed `std::string`; `CString` is the allocation now).
unsafe extern "C" fn module_free_string(text: *mut c_char) {
    if text.is_null() {
        return;
    }
    // SAFETY: the string comes from `owned_text`/`owned_bytes` and is freed once.
    drop(unsafe { CString::from_raw(text) });
}

unsafe extern "C" {
    /// `std::system` (`System.launch`'s `xdg-open` and the rest), which the C++
    /// binding called.
    #[link_name = "system"]
    fn libc_system(command: *const c_char) -> c_int;
}

unsafe extern "C" fn module_launch(command: *const c_char) -> c_int {
    // SAFETY: the command is NULL or NUL-terminated; `system` takes either.
    unsafe { libc_system(command) }
}

/// `MkxpzEngineRubyModule`, in the header's order (`susanoo-host-ruby-module.h`).
static ENGINE_MODULE: susanoo_ruby::engine_module::EngineRubyModule =
    susanoo_ruby::engine_module::EngineRubyModule {
        rgss_version: engine_rgss_version,
        run_time: module_run_time,
        version: module_version,
        platform: module_platform,
        is_rosetta: module_is_rosetta,
        is_wine: module_is_wine,
        real_host_type: module_real_host_type,
        system_language: module_system_language,
        user_name: module_user_name,
        cpu_count: module_cpu_count,
        system_ram: module_system_ram,
        power: module_power,
        game_title: module_game_title,
        window_title: module_window_title,
        user_conf_path: module_user_conf_path,
        editor_flags: module_editor_flags,
        raw_settings: module_raw_settings,
        raw_setting: module_raw_setting,
        data_directory: module_data_directory,
        file_exists: module_file_exists,
        desensitize: module_desensitize,
        mount: module_mount,
        unmount: module_unmount,
        reload_path_cache: module_reload_path_cache,
        set_default_font_family: module_set_default_font_family,
        request_window_rename: module_request_window_rename,
        request_settings_menu: module_request_settings_menu,
        show_message_box: module_show_message_box,
        check_shutdown: module_check_shutdown,
        check_reset: module_check_reset,
        graphics_update: module_graphics_update,
        run_postload_scripts: module_run_postload_scripts,
        rpg_module: module_rpg_module,
        debug: module_debug,
        csv: module_csv,
        encoding: module_encoding,
        json: module_json,
        free_string: module_free_string,
        launch: module_launch,
    };

/* ---- MkxpzEngineRubyHost ------------------------------------------------- */

/// The host's file table, or NULL (the Rust side then raises the engine's error
/// for it).
unsafe extern "C" fn ruby_host_vfs() -> *const susanoo_ruby::host::HostVfs {
    &crate::vfs_host::HOST_VFS as *const _ as *const susanoo_ruby::host::HostVfs
}

unsafe extern "C" fn ruby_host_http() -> *const susanoo_ruby::host::HostHttp {
    &crate::http_host::HOST_HTTP as *const _ as *const susanoo_ruby::host::HostHttp
}

unsafe extern "C" fn ruby_host_json() -> *const susanoo_ruby::host::HostJson {
    &crate::json_host::HOST_JSON as *const _ as *const susanoo_ruby::host::HostJson
}

/// `FileSystem::openReadRaw`'s handle for a game file, the name normalised as
/// `openReadRaw` normalises it; NULL when the file cannot be opened (the Rust
/// side raises `Errno::ENOENT` with the name, as the engine's `NoFileError` did).
unsafe extern "C" fn ruby_host_open_read(path: *const c_char) -> *mut c_void {
    // SAFETY: the name is NULL or NUL-terminated.
    let path = normalize_path(&unsafe { text_arg(path) }, false);
    crate::vfs_host::open_now(&path)
}

/// `MkxpzEngineRubyHost`, in the header's order (`susanoo-host-ruby-host.h`).
static ENGINE_HOST: susanoo_ruby::host::EngineRubyHost = susanoo_ruby::host::EngineRubyHost {
    vfs: ruby_host_vfs,
    http: ruby_host_http,
    json: ruby_host_json,
    open_read: ruby_host_open_read,
};

#[cfg(test)]
mod tests {
    use super::*;

    /// The platform answers are the engine's `MKXPZ_PLATFORM_*` and
    /// `systemImpl::WineHostType`: Linux (2 / 1) on every host this engine
    /// builds for except macOS and the BSDs.
    #[test]
    fn the_platform_answers_are_the_engines() {
        let platform = platform();
        assert!([1, 2, 3].contains(&platform), "{platform}");
        let host = real_host_type();
        assert!([1, 2, 3].contains(&host), "{host}");
        if cfg!(target_os = "linux") || cfg!(target_os = "android") {
            assert_eq!(platform, PLATFORM_LINUX);
            assert_eq!(host, 1);
        }
    }

    /// `copyText`: a C string's text ends at its first NUL.
    #[test]
    fn owned_text_cuts_at_a_nul() {
        let cut = owned_bytes(b"abc\0def");
        assert!(!cut.is_null());
        // SAFETY: the value comes from `owned_bytes` and is read once, here.
        assert_eq!(unsafe { CStr::from_ptr(cut) }.to_bytes(), b"abc");
        // SAFETY: freed once, here.
        drop(unsafe { CString::from_raw(cut) });
        let empty = owned_text("abc");
        // SAFETY: as above.
        assert_eq!(unsafe { CStr::from_ptr(empty) }.to_bytes(), b"abc");
        // SAFETY: as above.
        drop(unsafe { CString::from_raw(empty) });
    }

    /// `System::VERSION` is `MKXPZ_VERSION "/" MKXPZ_GIT_HASH`: the engine's
    /// meson version and the commit `build.rs` asked git for.
    #[test]
    fn the_version_is_the_engines() {
        let text = version_text();
        // SAFETY: a static C string the module keeps.
        let text = unsafe { CStr::from_ptr(text) }
            .to_string_lossy()
            .into_owned();
        assert!(text.starts_with("2.4.2/"), "{text}");
        assert!(text.len() > "2.4.2/".len(), "{text}");
    }

    /// `module RPG`'s three sources: the files the C++ embedded as `.xxd`
    /// arrays, one per RGSS version.
    #[test]
    fn the_rpg_sources_are_the_ruby_files() {
        for (source, name) in [(RPG_1, "1"), (RPG_2, "2"), (RPG_3, "3")] {
            let text = String::from_utf8_lossy(source);
            assert!(text.contains("module RPG"), "RGSS{name}");
            assert!(text.len() > 1000, "RGSS{name}");
        }
    }
}
