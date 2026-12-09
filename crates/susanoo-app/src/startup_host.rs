//! The engine's start-up and its end, performed here.
//!
//! The deleted `main.cpp` did this: which folder it enters from argv, what it
//! prints, whether the host has everything the game needs, and in which order
//! it creates the run, starts the RGSS thread, runs the event loop and shuts
//! down. The steps used to be a plan the engine walked with its own objects;
//! now the objects are Rust too — the run's synchronisation state
//! (`sync_host.rs`), its event loop (`event_loop.rs`), the run itself
//! (`shared_host.rs`), the configuration (`config_host.rs`) and the Ruby VM
//! (`ruby_host.rs`, `susanoo-ruby`'s `vm.rs` and `runner.rs`) — so the order is
//! one Rust function.
//!
//! The order is the engine's and it is kept: the working directory before the
//! configuration, the configuration before the version check, the window's
//! title, fullscreen and screen saver, the event thread, the run's data, the
//! two sizes, the key bindings, the RGSS thread, the loop, and then the
//! terminate, wait, join, message and cleanup sequence. The two threads are the
//! same two: the calling thread runs the loop, a second one runs the run and
//! the VM.
//!
//! The run's two handles are kept in `engine::EngineRun` for the message box,
//! the text field and the two script calls. Nothing here throws and nothing
//! longjmps: a termination is a value (`MkxpzRubyFailure`) raised inside a
//! `magnus` call.

use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::config_host::{self, HOST_CONFIG, field};
use crate::event_loop;
use crate::rgss_input;
use crate::ruby_host::{self, RunnerScripts, VmConfig};
use crate::shared_host;
use crate::sync_host::{self, HOST_SYNC};
use crate::window;

/// `MKXPZ_SHARED_STARTED` (the old host ABI): the run is up.
const SHARED_STARTED: c_int = 0;

/// How long the engine waits for the RGSS thread's acknowledgement, and how
/// often: a thousand ten-millisecond sleeps, as `mkxpz_main` always did.
const ACK_TRIES: i32 = 1000;
const ACK_MS: u64 = 10;

/// The game folder flag the engine's own command line carries.
#[cfg(target_os = "android")]
const GAME_FOLDER_FLAG: &str = "--mkxpz-game-folder=";

/// Whether a run is in progress. It is what `currentRun() != NULL` answered,
/// which the event loop's configuration reads once at start-up.
static RUN_ACTIVE: AtomicBool = AtomicBool::new(false);

/// The sync handle of the run in progress, as a word: the acknowledgement the
/// VM makes after `ruby_cleanup` and the runner's stop test are plain C
/// callbacks with no user pointer to carry it.
static RUN_SYNC: AtomicUsize = AtomicUsize::new(0);

/// One run's handles (`engine::EngineRun`).
#[derive(Clone, Copy)]
struct Run {
    sync: *mut c_void,
    event: *mut c_void,
}

// SAFETY: both are handles of the host's own thread-safe state (atomics, a
// mutex and a condition variable), shared between the engine's threads exactly
// as `RGSSThreadData` was: the sync state is what they synchronise through.
unsafe impl Send for Run {}

impl Default for Run {
    fn default() -> Self {
        Self {
            sync: std::ptr::null_mut(),
            event: std::ptr::null_mut(),
        }
    }
}

/// Whether a run is in progress (`currentRun() != NULL`).
pub(crate) fn run_active() -> bool {
    RUN_ACTIVE.load(Ordering::SeqCst)
}

/// The one step list of `mkxpz_main`, in the order the game depends on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    /// The window title.
    WindowTitle,
    /// Enter or leave fullscreen.
    Fullscreen,
    /// Stop the screen saver.
    ScreenSaver,
    /// Forget syncToRefreshrate: the display has no refresh rate.
    NoSync,
    /// Create the event thread.
    EventThread,
    /// Create the RGSS thread data (the run's synchronisation state).
    RgssData,
    /// Post the window's size.
    WindowSize,
    /// Post the drawable's size.
    DrawableSize,
    /// Post the key bindings.
    Bindings,
    /// Start the RGSS thread.
    RgssThread,
    /// Run the event loop until the game ends.
    EventLoop,
    /// Ask the RGSS thread to stop.
    Terminate,
    /// Wait for its acknowledgement.
    WaitAck,
    /// Join the RGSS thread when it acknowledged.
    Join,
    /// It did not: show the stuck message.
    Stuck,
    /// The RGSS thread reported a script error: print it and show it.
    ReportError,
    /// Drop the events left over.
    Cleanup,
    /// "Shutting down." and return.
    Shutdown,
}

/// The steps, in order: the window first, then the run, then the loop and its
/// shutdown handshake. A display with no refresh rate cannot sync to it.
fn steps(refresh_rate: i32) -> Vec<Step> {
    let mut steps = vec![Step::WindowTitle, Step::Fullscreen, Step::ScreenSaver];
    if refresh_rate == 0 {
        steps.push(Step::NoSync);
    }
    steps.extend([
        Step::EventThread,
        Step::RgssData,
        Step::WindowSize,
        Step::DrawableSize,
        Step::Bindings,
        Step::RgssThread,
        Step::EventLoop,
        Step::Terminate,
        Step::WaitAck,
        Step::Join,
        Step::Stuck,
        Step::ReportError,
        Step::Cleanup,
        Step::Shutdown,
    ]);
    steps
}

/// The working directory rules `mkxpz_main` had before it read the
/// configuration.
///
/// Android gives the process no useful working directory, so the engine enters
/// the folder the game was started with (`--mkxpz-game-folder=`) and says so.
/// Everywhere else the caller has already entered the game folder
/// (`engine::run`), and the engine changes nothing — the desktop default of a
/// build without `WORKDIR_CURRENT` is not built in either of this repository's
/// engine builds.
fn working_directory(arguments: &[String]) -> Vec<String> {
    #[cfg(target_os = "android")]
    {
        for argument in arguments.iter().skip(1) {
            let Some(folder) = argument.strip_prefix(GAME_FOLDER_FLAG) else {
                continue;
            };
            return vec![if std::env::set_current_dir(folder).is_ok() {
                format!("Entered game folder {folder}")
            } else {
                format!("Could not enter game folder {folder}")
            }];
        }
    }
    let _ = arguments;
    Vec::new()
}

/// `printRgssVersion`: the makers' names, as the engine printed them.
fn version_message(rgss_version: i32) -> String {
    let maker = match rgss_version {
        1 => "XP",
        2 => "VX",
        3 => "VX Ace",
        _ => "",
    };
    format!("RGSS version {rgss_version} (RPG Maker {maker})")
}

/// The configuration's texts, as the engine's `Config` reads them.
fn text(field: i32) -> String {
    // SAFETY: the table is the host's own; the text belongs to the resolution.
    let text = unsafe { (HOST_CONFIG.text)(std::ptr::null_mut(), field) };
    if text.is_null() {
        return String::new();
    }
    // SAFETY: forwarded precondition.
    unsafe { CStr::from_ptr(text) }
        .to_string_lossy()
        .into_owned()
}

/// One of the configuration's integer fields.
fn number(field: i32) -> i32 {
    // SAFETY: the table is the host's own.
    unsafe { (HOST_CONFIG.number)(std::ptr::null_mut(), field) }
}

/// Writes one of the configuration's integer fields.
fn set_number(field: i32, value: i32) {
    // SAFETY: the table is the host's own.
    unsafe { (HOST_CONFIG.set_number)(std::ptr::null_mut(), field, value) };
}

/// The engine prints `Config::read`'s messages in the order the reading made
/// them, before anything else.
fn print_configuration_messages() {
    // SAFETY: the table is the host's own.
    let count = unsafe { (HOST_CONFIG.message_count)(std::ptr::null_mut()) };
    for index in 0..count {
        // SAFETY: as above.
        let message = unsafe { (HOST_CONFIG.message)(std::ptr::null_mut(), index) };
        if !message.is_null() {
            let text = unsafe { CStr::from_ptr(message) }.to_string_lossy();
            crate::host::log(&text);
        }
    }
}

/// `Config::read`: resolves the configuration from the command line, prints
/// what the reading reported and answers why it failed.
fn load_configuration(arguments: &[String]) -> Result<(), String> {
    let owned: Vec<CString> = arguments
        .iter()
        .map(|argument| CString::new(argument.as_str()).unwrap_or_default())
        .collect();
    let pointers: Vec<*const c_char> = owned.iter().map(|argument| argument.as_ptr()).collect();
    let argc = c_int::try_from(pointers.len()).unwrap_or(0);

    // `Config::features()` of this repository's engine builds: the extra
    // shaders were never compiled in, so the option table is the plain one.
    const FEATURES: u32 = 0;

    // SAFETY: the arguments are NUL-terminated and live for the call; the table
    // is the host's own.
    let status =
        unsafe { (HOST_CONFIG.load)(std::ptr::null_mut(), argc, pointers.as_ptr(), FEATURES) };

    print_configuration_messages();

    match status {
        config_host::CONFIG_OK => Ok(()),
        config_host::CONFIG_GAME_FOLDER_FAILED => Err(format!(
            "Unable to switch into gameFolder {}",
            text(field::GAME_FOLDER)
        )),
        _ => {
            // SAFETY: the table is the host's own; the error is valid until the
            // next load.
            let error = unsafe { (HOST_CONFIG.error)(std::ptr::null_mut()) };
            let message = if error.is_null() {
                String::new()
            } else {
                // SAFETY: forwarded precondition.
                unsafe { CStr::from_ptr(error) }
                    .to_string_lossy()
                    .into_owned()
            };
            Err(message)
        }
    }
}

/// `showInitError`: the message the game cannot start for, printed and shown.
fn show_init_error(message: &str) {
    crate::host::log(message);
    // The library shows it too: this is a start-up that never reached a frame,
    // and the player goes back there.
    crate::startup_progress::set_failure(message);
    window::show_message("mkxp-z", message);
}

/// The run's flags, through the host's sync table.
fn set_flag(sync: *mut c_void, flag: i32, value: bool) {
    if !sync.is_null() {
        // SAFETY: the handle is the run's, live for the call.
        unsafe { (HOST_SYNC.set_flag)(sync, flag, i32::from(value)) };
    }
}

/// One of the run's flags.
fn flag(sync: *mut c_void, flag: i32) -> bool {
    // SAFETY: the handle is the run's, live for the call.
    !sync.is_null() && unsafe { (HOST_SYNC.flag)(sync, flag) } != 0
}

/// Posts one of the run's two window-size messages.
fn post_size(sync: *mut c_void, message: i32, width: i32, height: i32) {
    if !sync.is_null() {
        // SAFETY: the handle is the run's, live for the call.
        unsafe { (HOST_SYNC.post_size)(sync, message, width, height) };
    }
}

/// The acknowledgement the VM makes once it is cleaned up: the RGSS thread has
/// nothing left to run.
unsafe extern "C" fn acknowledge_run() {
    let sync = RUN_SYNC.load(Ordering::SeqCst) as *mut c_void;
    set_flag(sync, sync_host::flag::TERM_ACK, true);
}

/// The runner's stop test (`RGSSThreadData::rqTerm`), which it reads between
/// sections.
unsafe extern "C" fn terminate_requested() -> c_int {
    let sync = RUN_SYNC.load(Ordering::SeqCst) as *mut c_void;
    c_int::from(flag(sync, sync_host::flag::TERM))
}

/// A list of the configuration's texts, copied.
fn config_list(list: i32) -> Vec<CString> {
    // SAFETY: the table is the host's own.
    let count = unsafe { (HOST_CONFIG.count)(std::ptr::null_mut(), list) };
    (0..count)
        .map(|index| {
            // SAFETY: as above; the index is below the count.
            let item = unsafe { (HOST_CONFIG.item)(std::ptr::null_mut(), list, index) };
            if item.is_null() {
                CString::default()
            } else {
                // SAFETY: forwarded precondition.
                unsafe { CStr::from_ptr(item) }.to_owned()
            }
        })
        .collect()
}

/// The VM's configuration and the strings behind its pointers. Boxed before
/// [`VmOwned::point`] so that the pointers name the heap's copy and stay valid
/// for the call, as the C++ `MkxpzRubyVmConfig` did.
struct VmOwned {
    launch_args: Vec<CString>,
    launch_arg_ptrs: Vec<*const c_char>,
    loadpaths: Vec<CString>,
    loadpath_ptrs: Vec<*const c_char>,
    preload: Vec<CString>,
    preload_ptrs: Vec<*const c_char>,
    postload: Vec<CString>,
    postload_ptrs: Vec<*const c_char>,
    script_pack: CString,
    custom_script: CString,
    scripts: RunnerScripts,
    vm: VmConfig,
}

impl VmOwned {
    fn new() -> Box<Self> {
        let mut owned = Box::new(Self {
            launch_args: config_list(field::LAUNCH_ARGS),
            launch_arg_ptrs: Vec::new(),
            loadpaths: config_list(field::RUBY_LOADPATHS),
            loadpath_ptrs: Vec::new(),
            preload: config_list(field::PRELOAD_SCRIPTS),
            preload_ptrs: Vec::new(),
            postload: config_list(field::POSTLOAD_SCRIPTS),
            postload_ptrs: Vec::new(),
            script_pack: CString::new(text(field::GAME_SCRIPTS).into_bytes()).unwrap_or_default(),
            custom_script: CString::new(text(field::CUSTOM_SCRIPT).into_bytes())
                .unwrap_or_default(),
            scripts: RunnerScripts {
                script_pack: std::ptr::null(),
                custom_script: std::ptr::null(),
                use_script_names: 0,
                preload_scripts: std::ptr::null(),
                preload_count: 0,
                postload_scripts: std::ptr::null(),
                postload_count: 0,
            },
            vm: VmConfig {
                jit_enabled: 0,
                jit_verbose_level: 0,
                jit_max_cache: 0,
                jit_min_calls: 0,
                yjit_enabled: 0,
                launch_args: std::ptr::null(),
                launch_arg_count: 0,
                ruby_loadpaths: std::ptr::null(),
                ruby_loadpath_count: 0,
                current_directory: std::ptr::null(),
                scripts: std::ptr::null(),
                terminate_requested: Some(terminate_requested),
            },
        });
        owned.point();
        owned
    }

    /// Points the two structs at the strings this value owns.
    fn point(&mut self) {
        self.launch_arg_ptrs = pointers(&self.launch_args);
        self.loadpath_ptrs = pointers(&self.loadpaths);
        self.preload_ptrs = pointers(&self.preload);
        self.postload_ptrs = pointers(&self.postload);
        let launch_args = list(&self.launch_arg_ptrs);
        let loadpaths = list(&self.loadpath_ptrs);
        let preload = list(&self.preload_ptrs);
        let postload = list(&self.postload_ptrs);
        self.scripts = RunnerScripts {
            script_pack: self.script_pack.as_ptr(),
            custom_script: self.custom_script.as_ptr(),
            use_script_names: i32::from(number(field::USE_SCRIPT_NAMES) != 0),
            preload_scripts: preload.0,
            preload_count: preload.1,
            postload_scripts: postload.0,
            postload_count: postload.1,
        };
        let scripts: *const RunnerScripts = &self.scripts;
        self.vm = VmConfig {
            jit_enabled: number(field::JIT_ENABLED),
            jit_verbose_level: number(field::JIT_VERBOSE_LEVEL),
            jit_max_cache: number(field::JIT_MAX_CACHE),
            jit_min_calls: number(field::JIT_MIN_CALLS),
            yjit_enabled: number(field::YJIT_ENABLED),
            launch_args: launch_args.0,
            launch_arg_count: launch_args.1,
            ruby_loadpaths: loadpaths.0,
            ruby_loadpath_count: loadpaths.1,
            // A build without WORKDIR_CURRENT is not one of this repository's,
            // so the load paths are never completed with the current folder.
            current_directory: std::ptr::null(),
            scripts,
            terminate_requested: Some(terminate_requested),
        };
    }
}

/// The C string pointers of a list, in order.
fn pointers(items: &[CString]) -> Vec<*const c_char> {
    items.iter().map(|item| item.as_ptr()).collect()
}

/// A list's pointer and length, as the C structs take them (NULL when empty).
fn list(items: &[*const c_char]) -> (*const *const c_char, usize) {
    if items.is_empty() {
        (std::ptr::null(), 0)
    } else {
        (items.as_ptr(), items.len())
    }
}

/// The RGSS thread: the run, then the scripts, then the acknowledgement and
/// the run's end — the order `rgssThreadFun` had.
fn rgss_thread(run: Run, refresh_rate: i32, error: Arc<Mutex<String>>) {
    RUN_SYNC.store(run.sync as usize, Ordering::SeqCst);
    RUN_ACTIVE.store(true, Ordering::SeqCst);
    /* The message box, the text field and the script's stop test read the
     * run from here. */
    let engine_run = crate::engine::EngineRun {
        sync: run.sync,
        event: run.event,
    };
    crate::engine::set_engine_run(Some(&engine_run));

    /* The run: the file system, the fonts, Input, Audio and Graphics, in the
     * order SharedState::initInstance made them (shared_host.rs). The error
     * message is the host's, as the engine's exception's text was. */
    let started = shared_host::begin_run(refresh_rate, run.sync, run.event);
    if started != SHARED_STARTED {
        let message = shared_host::last_error();
        crate::startup_progress::set_failure(&message);
        RUN_ACTIVE.store(false, Ordering::SeqCst);
        crate::engine::set_engine_run(None);
        if let Ok(mut slot) = error.lock() {
            *slot = message;
        }
        /* `rgssThreadError`: the message, the loop's stop and the ack. */
        crate::sync_host::mark_rgss_finished(run.sync);
        event_loop::request_termination(run.event);
        set_flag(run.sync, sync_host::flag::TERM_ACK, true);
        return;
    }

    /* The VM's whole lifecycle: ruby_sysinit through ruby_cleanup, the classes
     * and the script runner (ruby_host.rs, crates/susanoo-ruby). The
     * acknowledgement follows the cleanup. */
    crate::startup_progress::set(crate::startup_progress::Stage::Engine);
    let vm = VmOwned::new();
    ruby_host::run_vm_now(&vm.vm, Some(acknowledge_run));

    /* Start script execution finished: acknowledge, stop the loop and end the
     * run. From here the thread never reaches a frame boundary again, so a halt
     * that arrives while the loop is still winding down must not wait for this
     * thread's acknowledgement. */
    crate::sync_host::mark_rgss_finished(run.sync);
    set_flag(run.sync, sync_host::flag::TERM_ACK, true);
    event_loop::request_termination(run.event);
    shared_host::finish_run();
    RUN_ACTIVE.store(false, Ordering::SeqCst);
    crate::engine::set_engine_run(None);
}

/// The engine's start-up and its end: the one entry the host's `engine::run`
/// and the `run_engine` example call with the engine's own command line.
///
/// Answers the engine's status: 0 for a run that started and stopped however it
/// ended (a game's own quit is not a failure), 1 for a start-up that never got
/// as far as the script runner (the configuration could not be loaded). The
/// window decides what to *show* from the failure message, not from the number;
/// the number is what the host logs and what a direct game's exit status means.
pub fn run(arguments: &[String]) -> i32 {
    /* The argv rules before the configuration: the game folder on Android. */
    for message in working_directory(arguments) {
        crate::host::log(&message);
    }

    /* Now we load the config (the host resolves and keeps it). */
    if let Err(message) = load_configuration(arguments) {
        show_init_error(&message);
        return 1;
    }

    /* The host decides the rest of the start-up from what the configuration
     * and the window are. */
    let rgss_version = number(field::RGSS_VERSION);
    let refresh_rate = window::refresh_rate_hz();
    let fullscreen = number(field::FULLSCREEN) != 0;
    let window_title = text(field::WINDOW_TITLE);
    let game_title = text(field::GAME_TITLE);
    let custom_data_path = text(field::CUSTOM_DATA_PATH);

    crate::host::log(&version_message(rgss_version));

    let stuck_message =
        format!("The RGSS script seems to be stuck. {game_title} will now force quit.");

    /* A debug check, not a rule: the game runs with what Game.ini names. */
    debug_assert!(
        (1..=3).contains(&rgss_version),
        "the RGSS version the configuration resolved: {rgss_version}"
    );

    /* The objects the steps act on. The RGSS thread reads and writes the run,
     * so the handles outlive it; a thread that was never acknowledged is left
     * running, which ends the process, as it always did. */
    let mut run = Run::default();
    let mut thread: Option<std::thread::JoinHandle<()>> = None;
    let mut acknowledged = false;
    let error: Arc<Mutex<String>> = Arc::new(Mutex::new(String::new()));

    for step in steps(refresh_rate) {
        match step {
            Step::WindowTitle => window::request_title(&window_title),

            Step::Fullscreen => window::request_fullscreen(fullscreen),

            Step::ScreenSaver => window::keep_screen_awake(),

            Step::NoSync => set_number(field::SYNC_TO_REFRESHRATE, 0),

            Step::EventThread => run.event = event_loop::create_state(),

            Step::RgssData => {
                // SAFETY: the table is the host's own.
                run.sync = unsafe { (HOST_SYNC.create)() };
                /* `rqResetFinish` starts set: the reset is not in progress. */
                set_flag(run.sync, sync_host::flag::RESET_FINISH, true);
            }

            Step::WindowSize => {
                let (width, height) = window::drawable();
                post_size(run.sync, sync_host::size::WINDOW, width, height);
            }

            Step::DrawableSize => {
                let (width, height) = window::drawable();
                post_size(run.sync, sync_host::size::DRAWABLE, width, height);
            }

            Step::Bindings => {
                let Ok(directory) = CString::new(custom_data_path.as_str()) else {
                    crate::host::log("startup: the custom data path has a NUL");
                    continue;
                };
                rgss_input::load_bindings_now(rgss_version, &directory);
            }

            Step::RgssThread => {
                let thread_run = run;
                let error = Arc::clone(&error);
                match std::thread::Builder::new()
                    .name("rgss".into())
                    .spawn(move || rgss_thread(thread_run, refresh_rate, error))
                {
                    Ok(spawned) => thread = Some(spawned),
                    Err(err) => {
                        crate::host::log(&format!("startup: no RGSS thread: {err}"));
                        set_flag(run.sync, sync_host::flag::TERM_ACK, true);
                    }
                }
            }

            Step::EventLoop => event_loop::process_loop(run.event, run.sync),

            Step::Terminate => set_flag(run.sync, sync_host::flag::TERM, true),

            Step::WaitAck => {
                for attempt in 0..ACK_TRIES {
                    if flag(run.sync, sync_host::flag::TERM_ACK) {
                        crate::host::log(&format!(
                            "RGSS thread ack'd request after {}ms",
                            i64::from(attempt) * ACK_MS as i64
                        ));
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(ACK_MS));
                }
            }

            Step::Join => {
                /* If the RGSS thread ack'd the request, wait for it to shut
                 * down; otherwise abandon hope and end the process as is. */
                acknowledged = flag(run.sync, sync_host::flag::TERM_ACK);
                if acknowledged && let Some(spawned) = thread.take() {
                    let _ = spawned.join();
                }
            }

            Step::Stuck => {
                if !acknowledged {
                    window::show_message(&game_title, &stuck_message);
                }
            }

            Step::ReportError => {
                let message = error
                    .lock()
                    .map(|message| message.clone())
                    .unwrap_or_default();
                if !message.is_empty() {
                    crate::host::log(&message);
                    // The reason the player is looking at is also the reason the
                    // library shows if this start-up never reached a frame.
                    crate::startup_progress::set_failure(&message);
                    window::show_message(&game_title, &message);
                }
            }

            Step::Cleanup => event_loop::cleanup_state(run.event),

            Step::Shutdown => crate::host::log("Shutting down."),
        }
    }

    crate::startup_progress::reset();

    if !acknowledged {
        /* A thread that never acknowledged is still running: the engine used
         * to end the process when the thread object was destroyed, and nothing
         * is freed under it. */
        std::process::abort();
    }

    /* The RGSS thread acknowledged and was joined, so its data and the loop
     * follow it. */
    crate::engine::set_engine_run(None);
    RUN_ACTIVE.store(false, Ordering::SeqCst);
    if !run.sync.is_null() {
        // SAFETY: the run is over; the handle is destroyed once.
        unsafe { (HOST_SYNC.destroy)(run.sync) };
    }
    event_loop::destroy_state(run.event);
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_steps_are_the_engines_order() {
        assert_eq!(
            steps(60),
            vec![
                Step::WindowTitle,
                Step::Fullscreen,
                Step::ScreenSaver,
                Step::EventThread,
                Step::RgssData,
                Step::WindowSize,
                Step::DrawableSize,
                Step::Bindings,
                Step::RgssThread,
                Step::EventLoop,
                Step::Terminate,
                Step::WaitAck,
                Step::Join,
                Step::Stuck,
                Step::ReportError,
                Step::Cleanup,
                Step::Shutdown,
            ]
        );
        // A display with no refresh rate cannot sync to it.
        assert_eq!(steps(0)[3], Step::NoSync);
        assert_eq!(steps(0).len(), steps(60).len() + 1);
    }

    #[test]
    fn the_version_message_names_the_maker() {
        assert_eq!(version_message(1), "RGSS version 1 (RPG Maker XP)");
        assert_eq!(version_message(2), "RGSS version 2 (RPG Maker VX)");
        assert_eq!(version_message(3), "RGSS version 3 (RPG Maker VX Ace)");
        assert_eq!(version_message(0), "RGSS version 0 (RPG Maker )");
    }

    #[test]
    fn a_list_is_null_when_it_is_empty() {
        let (pointer, count) = list(&[]);
        assert!(pointer.is_null());
        assert_eq!(count, 0);
        let items = [CString::new("a").unwrap(), CString::new("b").unwrap()];
        let pointers = pointers(&items);
        let (pointer, count) = list(&pointers);
        assert!(!pointer.is_null());
        assert_eq!(count, 2);
        // The list names the same strings, in order.
        assert_eq!(unsafe { CStr::from_ptr(*pointer) }, items[0].as_c_str());
        assert_eq!(
            unsafe { CStr::from_ptr(*pointer.add(1)) },
            items[1].as_c_str()
        );
    }
}

/// The WASI guest's start-up: the same configuration and steps as [`run`],
/// up to the point where the native engine starts its RGSS thread, then the
/// first half of that thread (the run and the VM with its classes). The game's
/// scripts are left to the caller, which runs them on a fiber it steps one
/// frame at a time; nothing here starts a thread or waits for one.
#[cfg(target_os = "wasi")]
pub(crate) struct GuestRun {
    pub(crate) sync: *mut c_void,
    pub(crate) event: *mut c_void,
    pub(crate) vm: susanoo_ruby::vm::Vm,
    pub(crate) call: crate::ruby_host::VmCall,
    _owned: Box<VmOwned>,
    _engine_run: Box<crate::engine::EngineRun>,
}

#[cfg(target_os = "wasi")]
pub(crate) fn begin_guest(arguments: &[String]) -> Result<GuestRun, String> {
    for message in working_directory(arguments) {
        crate::host::log(&message);
    }
    load_configuration(arguments)?;
    let rgss_version = number(field::RGSS_VERSION);
    let refresh_rate = window::refresh_rate_hz();
    let custom_data_path = text(field::CUSTOM_DATA_PATH);
    crate::host::log(&version_message(rgss_version));

    let mut run = Run::default();
    for step in steps(refresh_rate) {
        match step {
            Step::WindowTitle => window::request_title(&text(field::WINDOW_TITLE)),
            Step::Fullscreen => window::request_fullscreen(number(field::FULLSCREEN) != 0),
            Step::ScreenSaver => window::keep_screen_awake(),
            Step::NoSync => set_number(field::SYNC_TO_REFRESHRATE, 0),
            Step::EventThread => run.event = event_loop::create_state(),
            Step::RgssData => {
                // SAFETY: the table is the host's own.
                run.sync = unsafe { (HOST_SYNC.create)() };
                set_flag(run.sync, sync_host::flag::RESET_FINISH, true);
            }
            Step::WindowSize => {
                let (width, height) = window::drawable();
                post_size(run.sync, sync_host::size::WINDOW, width, height);
            }
            Step::DrawableSize => {
                let (width, height) = window::drawable();
                post_size(run.sync, sync_host::size::DRAWABLE, width, height);
            }
            Step::Bindings => {
                if let Ok(directory) = CString::new(custom_data_path.as_str()) {
                    rgss_input::load_bindings_now(rgss_version, &directory);
                }
            }
            // The native engine's thread and loop; the guest's caller is both.
            _ => break,
        }
    }

    RUN_SYNC.store(run.sync as usize, Ordering::SeqCst);
    RUN_ACTIVE.store(true, Ordering::SeqCst);
    let engine_run = Box::new(crate::engine::EngineRun {
        sync: run.sync,
        event: run.event,
    });
    crate::engine::set_engine_run(Some(&engine_run));
    if shared_host::begin_run(refresh_rate, run.sync, run.event) != SHARED_STARTED {
        let message = shared_host::last_error();
        crate::startup_progress::set_failure(&message);
        return Err(message);
    }
    crate::startup_progress::set(crate::startup_progress::Stage::Engine);
    let owned = VmOwned::new();
    // SAFETY: `owned` holds the configuration and its strings for the run.
    let (vm, call) = unsafe { crate::ruby_host::start_vm(&owned.vm) }?;
    Ok(GuestRun {
        sync: run.sync,
        event: run.event,
        vm,
        call,
        _owned: owned,
        _engine_run: engine_run,
    })
}
