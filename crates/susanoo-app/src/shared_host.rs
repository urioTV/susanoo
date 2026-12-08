//! The run the engine's threads share (the old host ABI).
//!
//! `sharedstate.cpp` kept two kinds of rules between its objects: the per-frame
//! shutdown and reset check (`checkShutdown`, `checkReset`) and the order in
//! which the run was built — the file system's search path with the patched,
//! the game's archive, the game folder and the RTPs, then the path cache, then
//! the font sets; the font registry and the engine's default `Font`; the host's
//! `Input`; the audio mixer's shape; the graphics — and then torn down. Both
//! are this module's now, and the whole of the run's lifetime with them:
//! [`start`] builds it in the engine's order and [`finish`] ends it.
//!
//! What stays in C++ is the engine's own thread state (`RGSSThreadData`, its
//! flags and its `EventThread`) and the two Ruby calls (`checkShutdown` and
//! `checkReset`): `scriptBinding->terminate` and `reset` are `longjmp`s, so
//! nothing on that path may pass through Rust.

use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::panic::{self, AssertUnwindSafe};
use std::sync::{Mutex, MutexGuard};
use std::time::Instant;

use crate::config_host;
use crate::host::log;

/// What the per-frame check decides (`MKXPZ_SHARED_*` in the header).
const NOTHING: c_int = 0;
/// `MKXPZ_SHARED_TERMINATE` and `MKXPZ_SHARED_RESET`: the two decisions the
/// per-frame check can make (the old host ABI). Read outside this module
/// by the engine's own checks (`ruby_host.rs`).
pub(crate) const TERMINATE: c_int = 1;
pub(crate) const RESET: c_int = 2;

/// What a start answers (`MKXPZ_SHARED_*`).
const STARTED: c_int = 0;
const FAILED: c_int = 1;

/// `MKXPZ_SYNC_TERM` (the old host ABI): the loop's stop request.
const SYNC_TERM: i32 = 0;

/// The run in progress: the clock, the search path's state and the message of
/// a failed start. One run per process, and every call comes from the engine's
/// own threads; the mutex is there because the `Input` object reads the clock
/// from them as well.
#[derive(Default)]
struct Run {
    /// `SharedStatePrivate::startupTime`: the clock `runTime` counts from.
    started: Option<Instant>,
    /// The game's clock (`game_time`): the host's time, at the speed the game
    /// was run at, and where that accumulator was last folded in.
    game_clock: GameClock,
    /// `FileSystem::havePathCache`: whether the search path built one.
    path_cache: bool,
    /// Why the last start failed.
    error: CString,
}

/// The game's own clock: the host's monotonic time, accumulated at whatever
/// speed the game was running at.
///
/// Two clocks are needed once fast-forward exists. `run_time` is the host's:
/// the frame pacing, `Input`'s repeat timing and `Graphics.average_frame_rate`
/// measure the real machine. This one is the *game's*: `Graphics.delta`,
/// `System.delta` and `System.uptime` answer it, so code that paces itself by
/// the clock — a particle that moves by `delta`, a message that waits five
/// seconds, a game that sums its own time — runs at the multiplier like the
/// frame-driven code next to it. At 1× it is the host's clock exactly.
///
/// It is accumulated rather than multiplied on the way out, which is what keeps
/// it monotonic and free of jumps: a new multiplier applies to the interval
/// after it, never to the time already counted, and a pause or a reset starts a
/// fresh accumulation instead of moving the value.
struct GameClock {
    elapsed: f64,
    /// The speed in force over the interval that has not been folded in yet —
    /// the speed the game had *before* the last change.
    speed: f32,
    last: Option<Instant>,
}

impl Default for GameClock {
    fn default() -> Self {
        Self {
            elapsed: 0.0,
            // A run starts at 1× until the frame cycle is told otherwise.
            speed: 1.0,
            last: None,
        }
    }
}

impl GameClock {
    /// Folds the time since the last call into the clock at the speed that was
    /// in force, and answers the clock.
    fn advance(&mut self, now: Instant, speed: f32) -> f64 {
        if let Some(last) = self.last {
            let real = now.saturating_duration_since(last).as_secs_f64();
            self.elapsed += real * f64::from(self.speed);
        }
        self.last = Some(now);
        self.speed = speed;
        self.elapsed
    }

    /// Starts again at zero (a new run, or none).
    fn reset(&mut self) {
        *self = Self::default();
    }
}

static RUN: Mutex<Option<Run>> = Mutex::new(None);

fn run() -> MutexGuard<'static, Option<Run>> {
    RUN.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// `SharedState::runTime`: seconds since the run started, 0 before it did.
///
/// The host's real clock (`docs/rust-engine.md`, *The two clocks*).
pub(crate) fn run_time() -> f64 {
    let guard = run();
    match guard.as_ref().and_then(|run| run.started) {
        Some(started) => started.elapsed().as_secs_f64(),
        None => 0.0,
    }
}

/// The game's clock in seconds: `run_time` at the speed the game runs at
/// (`GameClock`). 0 before a run started, exactly `run_time` at 1×.
pub(crate) fn game_time() -> f64 {
    let mut guard = run();
    let Some(run) = guard.as_mut() else {
        return 0.0;
    };
    if run.started.is_none() {
        return 0.0;
    }
    run.game_clock
        .advance(Instant::now(), crate::engine::speed() as f32)
}

/// Records why a start failed (and logs it, as the engine's `Debug` did).
fn fail(run: &mut Run, message: String) -> c_int {
    log(&format!("shared: {message}"));
    run.error = CString::new(message.replace('\0', " ")).unwrap_or_default();
    FAILED
}

/// The name of the RGSS version's archive (`gameArchExt`).
fn archive_extension(rgss_version: i32) -> &'static str {
    match rgss_version {
        2 => ".rgss2a",
        3 => ".rgss3a",
        // RGSS1, and any version the configuration could not decide: the first
        // archiver, which is what a game with no usable Library= gets.
        _ => ".rgssad",
    }
}

/// The search path `SharedStatePrivate::init` mounted, in order: the patches,
/// the game's archive when it is there, the game folder and the RTPs.
fn mounts(rgss_version: i32, exec_name: &str, settings: &config_host::Settings) -> Vec<String> {
    let mut mounts: Vec<String> = settings
        .patches
        .iter()
        .map(|patch| String::from_utf8_lossy(patch).into_owned())
        .collect();
    let archive = format!("{exec_name}{}", archive_extension(rgss_version));
    if std::fs::File::open(&archive).is_ok() {
        log(&format!("archive: mounting {archive}"));
        mounts.push(archive);
    }
    mounts.push(".".to_string());
    for rtp in &settings.rtps {
        mounts.push(String::from_utf8_lossy(rtp).into_owned());
    }
    mounts
}

/// `FileSystem::createPathCache`: the folder listed, and the cache with it.
fn build_path_cache(run: &mut Run) {
    run.path_cache = true;
    crate::startup_progress::set(crate::startup_progress::Stage::Files);
    log("Loading path cache...");
    match crate::files::list_root(b".") {
        Some(_) => log("Path cache completed."),
        None => log("Path cache: the host could not list the game folder."),
    }
}

/// `FileSystem::initFontSets`: every "Fonts/" file handed to the registry.
fn build_font_sets() -> Result<(), String> {
    crate::startup_progress::set(crate::startup_progress::Stage::Fonts);
    let files =
        crate::files::font_files_now().ok_or_else(|| "The host has no font list".to_string())?;
    for name in files {
        let Ok(name) = String::from_utf8(name) else {
            continue;
        };
        let Ok(bytes) = crate::vfs_host::read_whole(name.as_bytes()) else {
            continue;
        };
        crate::font_host::add_file(&name, &bytes)?;
    }
    Ok(())
}

/// `MkxpzGraphicsStart`: what the engine's `Graphics` was constructed with.
fn graphics_start(
    settings: &config_host::Settings,
    refresh_rate: i32,
    sync: *mut c_void,
    event: *mut c_void,
) -> crate::graphics_engine::MkxpzGraphicsStart {
    crate::graphics_engine::MkxpzGraphicsStart {
        def_frame_rate: if settings.rgss_version == 1 { 40 } else { 60 },
        sync_to_refresh: c_int::from(settings.sync_to_refreshrate),
        refresh_rate,
        fixed_framerate: settings.fixed_framerate,
        vsync: c_int::from(settings.vsync),
        def_screen_w: settings.def_screen_w,
        def_screen_h: settings.def_screen_h,
        enable_hires: c_int::from(settings.enable_hires),
        framebuffer_scaling_factor: settings.framebuffer_scaling_factor,
        fixed_aspect_ratio: c_int::from(settings.fixed_aspect_ratio),
        frame_skip: c_int::from(settings.frame_skip),
        integer_scaling: c_int::from(settings.integer_scaling_active),
        last_mile_scaling: c_int::from(settings.integer_scaling_last_mile),
        sync,
        event,
    }
}

/// `SharedStatePrivate`'s construction, then its `init`: the file system, the
/// audio mixer, the font registry, the `Input` object and the graphics, then
/// the search path, the cache and the font sets, then the class defaults and
/// the engine's default `Font`. A failure leaves what was built in place, as
/// the engine's constructor did: the caller decides whether it goes (a real
/// failure) or stays for a game that is already on its way out.
fn start_run(refresh_rate: i32, sync: *mut c_void, event: *mut c_void, run: &mut Run) -> c_int {
    let Some(settings) = config_host::with_settings(|settings| settings.clone()) else {
        return fail(run, "the host has no configuration".to_string());
    };
    let rgss_version = settings.rgss_version;

    // `FileSystem`: a fresh search path, symbolic links allowed or not.
    crate::vfs_host::reset_to(settings.allow_symlinks);

    // The host's Audio object takes the mixer's shape once, before any call.
    let tracks = if settings.bgm_track_count > 0 {
        settings.bgm_track_count
    } else {
        1
    };
    crate::audio::configure_run(tracks, settings.se_source_count);

    // `SharedFontState`: the registry starts with the configuration's fonts.
    let knobs = config_host::font_knobs();
    if let Err(message) = crate::font_host::create_registry(
        knobs.scale,
        knobs.kerning,
        knobs.hinting,
        &knobs.solid,
        &knobs.substitutions,
    ) {
        return fail(run, message);
    }

    // `Input`: made with the run, at the frame rate the configuration asks for.
    crate::rgss_input::create_run(rgss_version, settings.fixed_framerate);

    // `Graphics`: the frame clock, the screen's record and the run's handles.
    let start = graphics_start(&settings, refresh_rate, sync, event);
    if let Err(message) = crate::graphics_engine::start_run(&start) {
        return fail(run, message);
    }

    // `init`: the search path, the path cache and the font sets.
    run.started = Some(Instant::now());
    run.game_clock.reset();
    for path in mounts(
        rgss_version,
        &String::from_utf8_lossy(&settings.exec_name),
        &settings,
    ) {
        let error = crate::vfs_host::mount_path(&path, None);
        if error != 0 {
            return fail(
                run,
                format!(
                    "Failed to mount {path} ({})",
                    crate::vfs_host::error_text(error)
                ),
            );
        }
    }
    if settings.path_cache {
        build_path_cache(run);
    }
    if let Err(message) = build_font_sets() {
        return fail(run, message);
    }

    // `initInstance`'s tail: the version's scene rules, the class defaults and
    // the engine's own default `Font`.
    // SAFETY: the scene table is the host's, installed before the engine starts.
    unsafe { (crate::scene_host::HOST_SCENE.set_version)(rgss_version.clamp(1, 3)) };
    if let Err(message) = crate::font_host::init_defaults(rgss_version) {
        return fail(run, message);
    }
    if let Err(message) = crate::font_host::create_default_object() {
        return fail(run, message);
    }
    STARTED
}

/// `SharedState::finiInstance`: what a run built goes again.
fn end_run(run: &mut Run) {
    crate::graphics_engine::finish_run();
    // `~FileSystem`: the search path is dropped.
    crate::vfs_host::reset_to(false);
    run.started = None;
    run.game_clock.reset();
    run.path_cache = false;
}

/// Whether the loop asked the run to stop (`RGSSThreadData::rqTerm`).
///
/// # Safety
/// `sync` is the run's handle, live for the call.
unsafe fn terminate_requested(sync: *mut c_void) -> bool {
    if sync.is_null() {
        return false;
    }
    // SAFETY: forwarded precondition.
    unsafe { (crate::sync_host::HOST_SYNC.flag)(sync, SYNC_TERM) != 0 }
}

/// # Safety
/// `text` is NULL or NUL-terminated.
unsafe fn text_of(text: *const c_char) -> String {
    if text.is_null() {
        return String::new();
    }
    // SAFETY: forwarded precondition.
    unsafe { CStr::from_ptr(text) }
        .to_string_lossy()
        .into_owned()
}

/// `MkxpzHostShared::start`.
///
/// A run whose file system could not be prepared while the player was already
/// quitting is not a failure: the engine let the script start so that it could
/// end, exactly as `SharedState::SharedState` did.
unsafe extern "C" fn start(
    _user: *mut c_void,
    refresh_rate: i32,
    sync: *mut c_void,
    event: *mut c_void,
) -> c_int {
    // The run is built without the lock: a call it makes may read the clock.
    let mut built = Run::default();
    let started = panic::catch_unwind(AssertUnwindSafe(|| {
        let status = start_run(refresh_rate, sync, event, &mut built);
        if status == STARTED {
            return STARTED;
        }
        // SAFETY: the handle is the run's, as start_run was given it.
        if unsafe { terminate_requested(sync) } {
            // The player quit while the run was being built: what is up stays
            // up for the script to end on, exactly as `SharedState`'s
            // constructor left it.
            return STARTED;
        }
        end_run(&mut built);
        FAILED
    }));
    let status = match started {
        Ok(status) => status,
        Err(_) => {
            log("shared: starting the run panicked");
            end_run(&mut built);
            built.error = CString::new("the run could not be started").unwrap_or_default();
            FAILED
        }
    };
    // Published either way: a failed start leaves its message here.
    *run() = Some(built);
    status
}

/// `MkxpzHostShared::finish`.
unsafe extern "C" fn finish(_user: *mut c_void) {
    let _ = panic::catch_unwind(AssertUnwindSafe(|| {
        if let Some(run) = run().as_mut() {
            end_run(run);
        }
    }));
}

/// `MkxpzHostShared::error`.
unsafe extern "C" fn error(_user: *mut c_void) -> *const c_char {
    // The pointer belongs to the run and outlives the lock: a start replaces it
    // only before it reports its own failure.
    run()
        .as_ref()
        .map_or(std::ptr::null(), |run| run.error.as_c_str().as_ptr())
}

/// `MkxpzHostShared::start`: the start-up's run.
pub(crate) fn begin_run(refresh_rate: i32, sync: *mut c_void, event: *mut c_void) -> c_int {
    // SAFETY: both handles are the run's, live for the call.
    unsafe { start(std::ptr::null_mut(), refresh_rate, sync, event) }
}

/// `MkxpzHostShared::finish`: the run's end, after the scripts returned.
pub(crate) fn finish_run() {
    // SAFETY: the entry takes no arguments but the host's (NULL) user pointer.
    unsafe { finish(std::ptr::null_mut()) }
}

/// `MkxpzHostShared::error`, copied: why the last start failed.
pub(crate) fn last_error() -> String {
    // SAFETY: the entry answers a pointer the run keeps until the next start.
    let text = unsafe { error(std::ptr::null_mut()) };
    if text.is_null() {
        return String::new();
    }
    // SAFETY: forwarded precondition.
    unsafe { CStr::from_ptr(text) }
        .to_string_lossy()
        .into_owned()
}

/// `MkxpzHostShared::frame`: what a termination or reset request turns into.
///
/// A termination wins: the engine asks for it first and never returns from it,
/// so a reset requested at the same time is not applied (as before).
unsafe extern "C" fn frame(
    _user: *mut c_void,
    terminate_requested: c_int,
    reset_requested: c_int,
) -> c_int {
    if terminate_requested != 0 {
        TERMINATE
    } else if reset_requested != 0 {
        RESET
    } else {
        NOTHING
    }
}

/// `MkxpzHostShared::runTime`.
unsafe extern "C" fn runtime(_user: *mut c_void) -> f64 {
    run_time()
}

/// `MkxpzHostShared::mount`: `FileSystem::addPath`.
///
/// # Safety
/// `path` and `point` are NULL or NUL-terminated.
unsafe extern "C" fn mount(
    _user: *mut c_void,
    path: *const c_char,
    point: *const c_char,
    reload: c_int,
) -> c_int {
    let path = unsafe { text_of(path) };
    let point = if point.is_null() {
        None
    } else {
        Some(unsafe { text_of(point) })
    };
    mount_now(&path, point.as_deref(), reload != 0)
}

/// `FileSystem::addPath` of a name, as `System.mount` asks for it: the host's
/// search path, and the path cache rebuilt when `reload` says so. The vfs error
/// code comes back (0 on success).
pub(crate) fn mount_now(path: &str, point: Option<&str>, reload: bool) -> c_int {
    let error = crate::vfs_host::mount_path(path, point);
    if error == 0 && reload {
        reload_path_cache();
    }
    error
}

/// `MkxpzHostShared::unmount`: `FileSystem::removePath`.
///
/// # Safety
/// `path` is NULL or NUL-terminated.
unsafe extern "C" fn unmount(_user: *mut c_void, path: *const c_char, reload: c_int) -> c_int {
    let path = unsafe { text_of(path) };
    unmount_now(&path, reload != 0)
}

/// `FileSystem::removePath`, as `System.unmount` asks for it.
pub(crate) fn unmount_now(path: &str, reload: bool) -> c_int {
    let error = crate::vfs_host::unmount_path(path);
    if error == 0 && reload {
        reload_path_cache();
    }
    error
}

/// `FileSystem::reloadPathCache`: nothing before a cache was built.
fn reload_path_cache() {
    let mut guard = run();
    let Some(run) = guard.as_mut() else {
        return;
    };
    if !run.path_cache {
        return;
    }
    build_path_cache(run);
}

/// `FileSystem::reloadPathCache`, as `System.reload_cache` asks for it.
pub(crate) fn reload_cache_now() {
    reload_path_cache();
}

/// `MkxpzHostShared::reloadPathCache`.
unsafe extern "C" fn reload_cache(_user: *mut c_void) {
    let _ = panic::catch_unwind(AssertUnwindSafe(reload_path_cache));
}

/// The table handed to the engine.
pub const HOST_SHARED: HostShared = HostShared {
    start,
    finish,
    error,
    frame,
    runtime,
    mount,
    unmount,
    reload_cache,
    user: std::ptr::null_mut(),
};

/// `MkxpzHostShared` from the old host ABI: the same fields, in the
/// header's order.
#[repr(C)]
pub struct HostShared {
    start: unsafe extern "C" fn(*mut c_void, i32, *mut c_void, *mut c_void) -> c_int,
    finish: unsafe extern "C" fn(*mut c_void),
    error: unsafe extern "C" fn(*mut c_void) -> *const c_char,
    frame: unsafe extern "C" fn(*mut c_void, c_int, c_int) -> c_int,
    runtime: unsafe extern "C" fn(*mut c_void) -> f64,
    mount: unsafe extern "C" fn(*mut c_void, *const c_char, *const c_char, c_int) -> c_int,
    unmount: unsafe extern "C" fn(*mut c_void, *const c_char, c_int) -> c_int,
    reload_cache: unsafe extern "C" fn(*mut c_void),
    user: *mut c_void,
}

/// The same decision as `frame`, for the engine's own modules (the graphics
/// engine's `Graphics.update`): the caller makes the Ruby call it means.
pub(crate) fn decide(terminate_requested: bool, reset_requested: bool) -> i32 {
    // SAFETY: the table is the host's, installed before the engine starts.
    unsafe {
        (HOST_SHARED.frame)(
            std::ptr::null_mut(),
            c_int::from(terminate_requested),
            c_int::from(reset_requested),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn settings(patches: &[&str], rtps: &[&str]) -> config_host::Settings {
        config_host::Settings {
            patches: patches
                .iter()
                .map(|patch| patch.as_bytes().to_vec())
                .collect(),
            rtps: rtps.iter().map(|rtp| rtp.as_bytes().to_vec()).collect(),
            exec_name: b"Game".to_vec(),
            ..config_host::Settings::default()
        }
    }

    #[test]
    fn the_archive_name_follows_the_rgss_version() {
        assert_eq!(archive_extension(1), ".rgssad");
        assert_eq!(archive_extension(2), ".rgss2a");
        assert_eq!(archive_extension(3), ".rgss3a");
        assert_eq!(archive_extension(0), ".rgssad");
    }

    #[test]
    fn the_search_path_is_mounted_in_the_engine_order() {
        // No archive in the test's working directory, unless one happens to be
        // there: the patches come first either way, the game folder before the
        // RTPs.
        let mounted = mounts(1, "Game", &settings(&["Patches"], &["RTP"]));
        assert_eq!(mounted.first().map(String::as_str), Some("Patches"));
        let folder = mounted
            .iter()
            .position(|path| path == ".")
            .expect("the game folder is mounted");
        assert_eq!(mounted.get(folder + 1).map(String::as_str), Some("RTP"));
        assert_eq!(mounted.last().map(String::as_str), Some("RTP"));
    }

    #[test]
    fn a_termination_wins_over_a_reset() {
        // SAFETY: the entry takes plain flags and an unused user pointer.
        let user = std::ptr::null_mut();
        assert_eq!(unsafe { frame(user, 1, 1) }, TERMINATE);
        assert_eq!(unsafe { frame(user, 0, 1) }, RESET);
        assert_eq!(unsafe { frame(user, 0, 0) }, NOTHING);
    }

    #[test]
    fn the_clock_counts_only_while_a_run_is_up() {
        *run() = Some(Run::default());
        assert_eq!(run_time(), 0.0);
        run().as_mut().unwrap().started = Some(Instant::now());
        assert!(run_time() >= 0.0);
        run().as_mut().unwrap().started = None;
        assert_eq!(run_time(), 0.0);
    }

    /// One interval of the game's clock at a known speed: the accumulator, not
    /// an instant multiplied on the way out.
    fn interval(clock: &mut GameClock, from: Instant, seconds: u64, speed: f32) -> f64 {
        clock.advance(from + Duration::from_secs(seconds), speed)
    }

    #[test]
    fn the_game_clock_is_the_host_clock_at_normal_speed() {
        let mut clock = GameClock::default();
        let start = Instant::now();
        assert_eq!(interval(&mut clock, start, 0, 1.0), 0.0);
        assert_eq!(interval(&mut clock, start, 2, 1.0), 2.0);
        assert_eq!(interval(&mut clock, start, 5, 1.0), 5.0);
    }

    #[test]
    fn the_game_clock_runs_at_the_multiplier() {
        let mut clock = GameClock::default();
        let start = Instant::now();
        interval(&mut clock, start, 0, 3.0);
        assert_eq!(interval(&mut clock, start, 1, 3.0), 3.0);
        assert_eq!(interval(&mut clock, start, 2, 3.0), 6.0);
    }

    /// 1× → 3× → 5× → 1×: the value never goes backwards, never steps at a
    /// change, and only the time after a change is at the new speed.
    #[test]
    fn a_new_multiplier_only_affects_the_time_after_it() {
        let mut clock = GameClock::default();
        let start = Instant::now();
        interval(&mut clock, start, 0, 1.0);
        assert_eq!(
            interval(&mut clock, start, 2, 1.0),
            2.0,
            "two seconds at 1x"
        );
        // The interval that ended just now was still at 1x.
        assert_eq!(interval(&mut clock, start, 3, 3.0), 3.0);
        // 3x from here: one more second is three seconds of game.
        assert_eq!(interval(&mut clock, start, 4, 3.0), 6.0);
        assert_eq!(interval(&mut clock, start, 5, 5.0), 9.0);
        assert_eq!(interval(&mut clock, start, 6, 5.0), 14.0);
        assert_eq!(interval(&mut clock, start, 7, 1.0), 19.0);
        assert_eq!(interval(&mut clock, start, 8, 1.0), 20.0);
    }

    /// A pause is not a frame of the game, but it is time: the clock keeps
    /// counting (as the host's does) and the engine re-arms `Graphics.delta`
    /// on the way out (`graphics_engine::pause_wait`), so nothing jumps.
    #[test]
    fn a_reset_starts_the_game_clock_again() {
        let mut clock = GameClock::default();
        let start = Instant::now();
        interval(&mut clock, start, 0, 5.0);
        assert_eq!(interval(&mut clock, start, 1, 5.0), 5.0);
        clock.reset();
        assert_eq!(clock.elapsed, 0.0);
        assert!(clock.last.is_none());
        assert_eq!(interval(&mut clock, start, 1, 1.0), 0.0);
        assert_eq!(interval(&mut clock, start, 2, 1.0), 1.0);
    }
}
