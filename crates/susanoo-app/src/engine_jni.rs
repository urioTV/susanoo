//! The engine's Android session: the JNI boundary a `ComponentActivity` uses.
//!
//! The host application is Android's alone — it owns the activity, the
//! `SurfaceView` and the input — and reaches the engine through
//! `dev.susanoo.app.engine.EngineBridge` and nothing else:
//!
//! * `EngineBridge.nativeCreate` binds `$HOME`/`$XDG_DATA_HOME` to Android app
//!   storage (the same saves and settings the launcher uses) and answers a
//!   session handle.
//! * the start prepares the launch (`susanoo_core::engine::prepare`: the game's
//!   own `saves/<name>-<hash>` directory and a `susanoo-engine.json` in the
//!   app's `runs/`), then runs the engine's own start-up and event loop on a
//!   thread of its own. The engine's window calls are kept for the host
//!   (`window::Op`) and the platform's events are pushed into the queue
//!   `event_loop.rs` already reads.
//! * the Kotlin side polls the start-up's stage, the engine's state, the first
//!   presented frame, the error and the engine's own requests (the soft
//!   keyboard, the screen-on flag);
//! * a pad appearing or going away arrives here too (`nativePadAdded`,
//!   `nativePadRemoved`), so the engine's per-device state learns the device
//!   before its first button and lets go of it when it leaves.
//!
//! Everything a player sees — the launcher, the pad, the pause menu, the
//! splash — belongs to the host application. The engine draws the game and
//! nothing else.
//!
//! ## Threading
//!
//! Every entry point may be called from any thread; the Kotlin host calls them
//! from its UI thread. They only push into queues and read atomics, except
//! `EngineBridge.nativeStart` (which prepares the launch, a few small files) and
//! `EngineBridge.nativeCreate` (which binds the process). The engine itself runs on the
//! `engine-jni` thread, which `EngineBridge.nativeStart` spawns and returns from.
//!
//! ## One engine per process
//!
//! The Ruby VM and the host's tables are made once, so one process runs one
//! game: a second `EngineBridge.nativeStart` in the same process answers
//! [`START_ALREADY_RAN`], and the Kotlin side is expected to restart its
//! `:engine` process for another game.
//!
//! ## The surface
//!
//! The renderer's `ANativeWindow` is `main_surface.rs`'s: this module carries
//! the platform's lifecycle across JNI (`nativeSurface`, `nativeSurfaceGone`,
//! `nativeResize`) and keeps the drawable size the engine lays its picture out
//! in. The first attach opens a GPU device and blocks, so it runs on a thread
//! of its own: the Kotlin UI thread never waits for a driver, and the engine's
//! thread waits (bounded) for an attach already in flight before it starts, so
//! the surface probe comes first. A detach for a generation cancels an attach
//! still in flight for it, as `main_surface` documents; a stale generation
//! changes nothing. `nativeFirstFramePresented` answers the presenter's
//! own "a frame of the game reached the surface", never a composition.
//!
//! Until the surface arrives the engine still runs and lays its picture out
//! with the size the platform last reported: only the picture is missing, and
//! the Kotlin host can see that by the first-frame poll answering false.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicI64, Ordering};
use std::sync::{Arc, LazyLock, Mutex};

use crate::events::Event;
use crate::startup_progress::Stage;
use crate::window::{self, MkxpzEvent};

// Which engine runs a game: the embedded WASI guest (the Android application's
// runtime), or the native engine as a development comparison.
mod backend;
// The WASI backend (`wasm-host` builds only): the same Kotlin ABI, the guest in
// place of the native engine. `start_session` picks it per run.
#[cfg(feature = "wasm-host")]
mod wasm;

/* ---- the contract, as the Kotlin side sees it --------------------------- */

/// What the Kotlin host polls: which stage of the start-up is running.
pub mod stage_code {
    pub const IDLE: i32 = 0;
    pub const SOUNDS: i32 = 1;
    pub const FILES: i32 = 2;
    pub const FONTS: i32 = 3;
    pub const ENGINE: i32 = 4;
    pub const RUNNING: i32 = 5;
}

/// What the Kotlin host polls: what the session is doing.
pub mod state {
    /// Created, not started.
    pub const CREATED: i32 = 0;
    /// The start-up is running on the engine's thread.
    pub const STARTING: i32 = 1;
    /// The script runner is running (the game may not have drawn yet).
    pub const RUNNING: i32 = 2;
    /// The engine stopped (its own quit, or the end of a script).
    pub const ENDED: i32 = 3;
    /// The engine stopped with a failure; the reason is pollable.
    pub const FAILED: i32 = 4;
}

/// `EngineBridge.nativeStart`'s answers.
pub mod start {
    /// Accepted: the engine's thread is starting.
    pub const ACCEPTED: i32 = 0;
    /// No session with that handle.
    pub const BAD_HANDLE: i32 = -1;
    /// This session was already started.
    pub const ALREADY_STARTED: i32 = -2;
    /// The engine already ran in this process; another needs a new process.
    pub const ALREADY_RAN: i32 = -3;
    /// The launch could not be prepared; the reason is pollable.
    pub const PREPARATION_FAILED: i32 = -4;
}

/// `nativeSurface`'s answers.
pub mod surface {
    /// The surface was handed to the renderer's own thread (the attach runs
    /// there and may take a while on the first call).
    pub const ACCEPTED: i32 = 0;
    /// The surface was refused now (no handle, no usable size, or an older
    /// generation than the current one).
    pub const REJECTED: i32 = 1;
}

/// `nativeResize`'s answers.
pub mod resized {
    /// The new size was applied and handed to the engine.
    pub const APPLIED: i32 = 1;
    /// A stale generation (a late callback): nothing changed.
    pub const IGNORED: i32 = 0;
    /// No session with that handle.
    pub const BAD_HANDLE: i32 = -1;
}

/// The session handle a call without one reads.
pub const NO_SESSION: i64 = 0;

/* ---- the surface's generation and size ---------------------------------- */

/// The surface generation the platform last announced and the drawable size
/// the engine lays its picture out in.
///
/// `main_surface.rs` owns the attachment itself (its generations, its probe and
/// its swapchain); this book is the JNI side's gate: it keeps a late resize or
/// detach for a generation the platform has already replaced from moving the
/// picture, and it is the drawable `window::drawable()` falls back to before a
/// surface is attached.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct SurfaceBook {
    /// The generation last announced (0 before the first surface).
    generation: u64,
    width: u32,
    height: u32,
}

impl SurfaceBook {
    /// A surface appeared (or came back) for `generation`. An older
    /// generation is a late callback: it must not replace the newer one.
    fn attach(&mut self, generation: u64, width: u32, height: u32) -> bool {
        if width == 0 || height == 0 || generation < self.generation {
            return false;
        }
        self.generation = generation;
        self.width = width;
        self.height = height;
        true
    }

    /// The current surface changed its size.
    ///
    /// Generation 0 is the provisional size before any surface exists; after
    /// that only the announced generation may resize the picture.
    fn resize(&mut self, generation: u64, width: u32, height: u32) -> bool {
        if width == 0 || height == 0 {
            return false;
        }
        if generation != self.generation {
            return false;
        }
        self.width = width;
        self.height = height;
        true
    }

    /// The current surface went away. Its size stays: the engine still lays
    /// its picture out while it is halted or waiting for the new surface.
    fn detach(&mut self, generation: u64) -> bool {
        generation == self.generation
    }

    /// The drawable size in pixels.
    fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }
}

static SURFACE: Mutex<SurfaceBook> = Mutex::new(SurfaceBook {
    generation: 0,
    width: 0,
    height: 0,
});

fn surface_book() -> std::sync::MutexGuard<'static, SurfaceBook> {
    SURFACE.lock().unwrap_or_else(|poison| poison.into_inner())
}

/// How many surface attaches are running right now.
///
/// The engine's thread waits for them before the start-up, so the driver's
/// probe for the surface happens before the renderer opens a device for the
/// run: `main_surface` documents that order.
static ATTACHING: LazyLock<(Mutex<usize>, std::sync::Condvar)> =
    LazyLock::new(|| (Mutex::new(0), std::sync::Condvar::new()));

fn attach_started() {
    let (count, _) = &*ATTACHING;
    *count.lock().unwrap_or_else(|poison| poison.into_inner()) += 1;
}

fn attach_finished() {
    let (count, ready) = &*ATTACHING;
    let mut count = count.lock().unwrap_or_else(|poison| poison.into_inner());
    *count = count.saturating_sub(1);
    if *count == 0 {
        ready.notify_all();
    }
}

/// Waits (bounded) for a surface attach that is already running.
///
/// A host that calls `nativeStart` right after `nativeSurface` does not wait on
/// the UI thread for a driver: the engine's own thread waits here instead, and
/// the probe still comes first. A driver that takes longer than the bound is
/// let go: the run starts, the renderer opens its own device, and the surface
/// is attached when it finishes (or retried under its generation).
///
/// Read by the native engine's thread (a development build, or any desktop
/// build) and by the guest's host; a release Android build without the guest
/// has neither caller, and this keeps it out.
#[cfg(any(not(target_os = "android"), debug_assertions, feature = "wasm-host"))]
fn wait_for_attach(limit: std::time::Duration) {
    let (count, ready) = &*ATTACHING;
    let mut count = count.lock().unwrap_or_else(|poison| poison.into_inner());
    let deadline = std::time::Instant::now() + limit;
    while *count > 0 {
        let now = std::time::Instant::now();
        if now >= deadline {
            crate::host::log(&format!(
                "engine: a surface attach is still running after {} ms; starting anyway",
                limit.as_millis()
            ));
            return;
        }
        let (guard, timeout) = ready
            .wait_timeout(count, deadline - now)
            .unwrap_or_else(|poison| poison.into_inner());
        count = guard;
        if timeout.timed_out() {
            return;
        }
    }
}

/// The size the engine lays its picture out in: the size `main_surface` has
/// attached, else the one the platform announced.
fn drawable_fallback() -> (u32, u32) {
    crate::main_surface::size().unwrap_or_else(|| surface_book().size())
}

/* ---- one session --------------------------------------------------------- */

/// What one Kotlin session owns.
pub(crate) struct Session {
    /// The start was claimed: one start per session.
    started: AtomicBool,
    /// 0 while the engine runs; [`state::ENDED`] or [`state::FAILED`] after.
    result: AtomicI32,
    /// The engine's status after it stopped.
    exit_code: AtomicI32,
    /// The app is in the background (one balanced foreground per background).
    background: AtomicBool,
    /// `None` until the engine's thread is started.
    thread: Mutex<Option<std::thread::JoinHandle<()>>>,
    /// Why the run failed: the terminal *cause*, kept for as long as the state
    /// says [`state::FAILED`].
    ///
    /// It is state, not an event: the host polls the state on a timer and asks
    /// for the reason after it, so a reason the first poll consumed would leave
    /// every later poll with "failed" and no text (the host's "the engine
    /// reported no reason"). It is written before the state (`finish`), so a
    /// poll that sees the terminal state finds the reason too.
    cause: Mutex<Option<String>>,
}

impl Session {
    fn new() -> Self {
        Self {
            started: AtomicBool::new(false),
            result: AtomicI32::new(0),
            exit_code: AtomicI32::new(0),
            background: AtomicBool::new(false),
            thread: Mutex::new(None),
            cause: Mutex::new(None),
        }
    }

    /// Claims the session's one start.
    fn claim(&self) -> Result<(), i32> {
        if self.started.swap(true, Ordering::SeqCst) {
            return Err(start::ALREADY_STARTED);
        }
        Ok(())
    }

    /// The state `nativeState` answers, from the start-up's stage.
    fn state_at(&self, running: bool) -> i32 {
        if !self.started.load(Ordering::SeqCst) {
            return state::CREATED;
        }
        let result = self.result.load(Ordering::SeqCst);
        if result != 0 {
            return result;
        }
        if running {
            state::RUNNING
        } else {
            state::STARTING
        }
    }

    fn state(&self) -> i32 {
        self.state_at(crate::startup_progress::stage() == Stage::Running)
    }

    /// The reason to show for one poll of the host.
    ///
    /// The terminal cause is part of the state and is answered every time while
    /// the run is [`state::FAILED`]; a message box is an event and is taken
    /// once, and only surfaces while there is no terminal cause. A box that
    /// ended the run is its cause, never a second message: `finish` drops the
    /// boxes still queued for it, so the host shows the whole text once instead
    /// of a truncated copy.
    fn take_error(&self) -> Option<String> {
        let cause = self
            .cause
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .clone();
        if self.result.load(Ordering::SeqCst) == state::FAILED
            && let Some(cause) = cause
        {
            return Some(cause);
        }
        window::take_message()
    }

    /// Stores the end of the run: the reason first, then the state, so a poll
    /// that sees a terminal state can always ask for the reason that produced
    /// it. A non-zero status fails the run even without a reason; a reason
    /// fails it even with status 0 (a message box that ended the run before it
    /// reached a frame).
    fn finish(&self, status: i32, cause: Option<String>) {
        if let Some(cause) = cause.as_ref() {
            *self
                .cause
                .lock()
                .unwrap_or_else(|poison| poison.into_inner()) = Some(cause.clone());
            // The boxes this run raised are the same failure; the cause above
            // is the whole text and is what the host shows.
            window::clear_messages();
        }
        self.exit_code.store(status, Ordering::SeqCst);
        self.result.store(
            if status != 0 || cause.is_some() {
                state::FAILED
            } else {
                state::ENDED
            },
            Ordering::SeqCst,
        );
    }
}

/// The engine has run in this process (the VM cannot start twice).
static ENGINE_RAN: AtomicBool = AtomicBool::new(false);

static NEXT_SESSION: AtomicI64 = AtomicI64::new(1);

static SESSIONS: LazyLock<Mutex<BTreeMap<i64, Arc<Session>>>> =
    LazyLock::new(|| Mutex::new(BTreeMap::new()));

fn sessions() -> std::sync::MutexGuard<'static, BTreeMap<i64, Arc<Session>>> {
    SESSIONS.lock().unwrap_or_else(|poison| poison.into_inner())
}

fn with_session<R>(id: i64, f: impl FnOnce(&Session) -> R) -> Option<R> {
    let session = sessions().get(&id).cloned()?;
    Some(f(&session))
}

/// Creates the process's session.
///
/// Called once by `EngineBridge.nativeCreate`; the process's storage and
/// libraries are bound before it by the JNI entry.
pub(crate) fn create_session(density: f32) -> i64 {
    let density = if density.is_finite() && density >= 1.0 {
        density
    } else {
        1.0
    };
    let id = NEXT_SESSION.fetch_add(1, Ordering::SeqCst);
    sessions().insert(id, Arc::new(Session::new()));
    crate::host::log(&format!(
        "engine: a JNI session (id {id}, {density} px per point)"
    ));
    id
}

/// Forgets a session; answers whether it existed.
fn destroy_session(id: i64) -> bool {
    let Some(session) = sessions().remove(&id) else {
        return false;
    };
    // A run still going is asked to stop. Its thread holds its own `Arc`, so
    // dropping the handle is safe; a thread that has ended is joined at once.
    stop_session(&session);
    if session.result.load(Ordering::SeqCst) != 0
        && let Some(thread) = session
            .thread
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .take()
    {
        let _ = thread.join();
    }
    true
}

/// Asks the engine to stop (async): its loop ends, the start-up shuts down.
fn stop_session(session: &Session) {
    if session.result.load(Ordering::SeqCst) != 0 || !session.started.load(Ordering::SeqCst) {
        return;
    }
    crate::host::log("engine: the host asked the game to stop");
    window::quit();
}

/// The launch's preparation, the launcher's own path: the same run directory,
/// the same per-game save directory, the same engine settings.
fn prepare_launch(
    game_dir: &Path,
    title: &str,
) -> Result<susanoo_core::engine::GameLaunch, String> {
    if !game_dir.is_dir() {
        return Err(format!(
            "game folder does not exist: {}",
            game_dir.display()
        ));
    }
    let settings = susanoo_core::settings::Settings::load(&susanoo_core::settings::default_path())
        .unwrap_or_default();
    let mut entry = susanoo_core::entry::GameEntry::new(game_dir);
    if !title.trim().is_empty() {
        entry.title = title.to_string();
    }
    if let Ok(Some(susanoo_core::GameLayout::Directory { executable, .. })) =
        susanoo_core::detect::probe(game_dir)
    {
        entry.executable = executable;
    }
    // The engine's own run directory for this game, under the app's data
    // root: a game started from the library and one started here share every
    // path.
    let run_dir = susanoo_core::settings::data_dir()
        .join("runs")
        .join(&entry.id);
    susanoo_core::engine::prepare(&settings.launch, &entry, &run_dir)
        .map_err(|error| error.to_string())
}

/// Starts the engine for a prepared launch: the thread is the engine's, this
/// call only prepares and spawns.
fn start_session(id: i64, game_dir: PathBuf, title: String) -> i32 {
    let Some(session) = sessions().get(&id).cloned() else {
        return start::BAD_HANDLE;
    };
    if let Err(error) = session.claim() {
        return error;
    }
    // Preparation first: it writes the run's files and a bad game folder must
    // not spend the process's one engine run. Only a launch that is ready to
    // start claims the engine (the Ruby VM can start once per process).
    let launch = match prepare_launch(&game_dir, &title) {
        Ok(launch) => launch,
        Err(message) => {
            crate::host::log(&format!("engine: {message}"));
            session.finish(1, Some(message));
            return start::PREPARATION_FAILED;
        }
    };
    // Which backend runs the game: the WASI guest on Android, decided from the
    // build and the run's request (`debug.susanoo.backend`, `engine_jni/wasm`).
    // A release Android build refuses the native engine, and a build without a
    // guest refuses both: this is never a silent fallback. The decision comes
    // before the process's one engine run is claimed, so a corrected setting
    // (or a rebuilt library) can still start a game.
    let choice = backend::choose(
        backend::Build {
            platform: if cfg!(target_os = "android") {
                backend::Platform::Android
            } else {
                backend::Platform::Desktop
            },
            #[cfg(feature = "wasm-host")]
            guest_available: wasm::available(),
            #[cfg(not(feature = "wasm-host"))]
            guest_available: false,
            comparison_build: cfg!(debug_assertions),
        },
        crate::render::setting("backend").as_deref(),
    );
    let wasm_backend = match choice {
        backend::Choice::Guest => {
            crate::host::log("engine: this run boots the game in the WASI guest");
            true
        }
        backend::Choice::Native { comparison } => {
            if comparison {
                crate::host::log(
                    "engine: this development build runs the native engine for \
                     comparison (debug.susanoo.backend=native)",
                );
            } else {
                crate::host::log("engine: this run boots the game in the native engine");
            }
            false
        }
        backend::Choice::Refused(reason) => {
            crate::host::log(&format!("engine: {reason}"));
            session.finish(1, Some(reason));
            return start::PREPARATION_FAILED;
        }
    };
    // A build without the guest has no WASI backend to run: `choose` refused it
    // above, and the thread body reads the flag only where the guest is
    // compiled. Nothing else changes.
    #[cfg(not(feature = "wasm-host"))]
    let _ = wasm_backend;
    if ENGINE_RAN.swap(true, Ordering::SeqCst) {
        let message = "the engine already ran in this process; the shell restarts it".to_string();
        crate::host::log(&format!("engine: {message}"));
        session.finish(1, Some(message));
        return start::ALREADY_RAN;
    }

    /* The host's own settings for this run, read once here: they are small
     * files, and the engine's thread must not spend its start on them. The
     * SoundFont (the one long cost) is loaded on the engine's thread. */
    let settings = susanoo_core::settings::Settings::load(&susanoo_core::settings::default_path())
        .unwrap_or_default();
    crate::render::set_ambilight(settings.launch.ambilight);
    crate::startup_progress::clear();
    window::reset_game_frame();
    // The presenter's own "a frame of the game reached the surface" belongs to
    // the run about to start, not to a previous one.
    crate::render::reset_game_presented();
    // Nothing the launcher's own loop left in the queue belongs to this run.
    window::clear_events();

    crate::host::log(&format!(
        "engine: starting \"{}\" from {} through the JNI session",
        launch.title,
        launch.game_dir.display()
    ));
    // The same marker the winit path logs, and the one the Android test
    // harness (android/dev/harness.sh) waits for: it proves the engine began
    // *that* game folder, not merely that Android delivered the intent.
    crate::host::log(&format!(
        "window: starting {} from {}",
        launch.title,
        launch.game_dir.display()
    ));
    let thread_session = Arc::clone(&session);
    let spawned = std::thread::Builder::new()
        .name("engine-jni".into())
        .spawn(move || {
            #[cfg(feature = "wasm-host")]
            if wasm_backend {
                wasm::run(thread_session, launch, settings);
                return;
            }
            // The release Android build has no way here: `choose` refuses
            // everything but the guest, and the guest returned above. The
            // native thread body is left out of such a build entirely, so a
            // game can never run in it even if the policy above were wrong.
            #[cfg(all(target_os = "android", not(debug_assertions)))]
            {
                let message = "the native engine is not part of a release Android \
                               build"
                    .to_string();
                crate::host::log(&format!("engine: {message}"));
                thread_session.finish(1, Some(message));
            }
            #[cfg(not(all(target_os = "android", not(debug_assertions))))]
            engine_thread(thread_session, launch, settings)
        });
    match spawned {
        Ok(thread) => {
            *session
                .thread
                .lock()
                .unwrap_or_else(|poison| poison.into_inner()) = Some(thread);
            start::ACCEPTED
        }
        Err(error) => {
            let message = format!("cannot start the engine's thread: {error}");
            crate::host::log(&format!("engine: {message}"));
            session.finish(1, Some(message));
            start::PREPARATION_FAILED
        }
    }
}

/// The engine's thread: the SoundFont, the start-up, the loop, and the end.
///
/// A development build's comparison path only. A release Android build has no
/// copy of this body at all: its games run in the WASI guest
/// (`engine_jni/backend.rs`, and the `cfg` at the spawn site).
#[cfg(not(all(target_os = "android", not(debug_assertions))))]
fn engine_thread(
    session: Arc<Session>,
    launch: susanoo_core::engine::GameLaunch,
    settings: susanoo_core::settings::Settings,
) {
    let started = std::time::Instant::now();
    // The surface's first attach opens a device and blocks; the host calls it
    // on its own thread and this thread waits for it here, so the probe comes
    // before the renderer opens the run's device (main_surface's rule 1).
    wait_for_attach(std::time::Duration::from_secs(10));
    crate::startup_progress::set(Stage::Sounds);
    // The whole start-up is caught, the SoundFont included: a panic anywhere on
    // this thread must still end the session, or the Kotlin host would poll
    // "starting" forever.
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // The SoundFont is the start-up's one long cost (about 1.7 s on a
        // phone); the game folder's listing is prepared beside it, as the
        // launcher does.
        crate::files::prepare_while(&launch.game_dir, || {
            crate::audio::install(&settings.launch);
            crate::host::log(&format!(
                "engine: sounds ready {} ms after the thread started",
                started.elapsed().as_millis()
            ));
        });
        crate::engine::run(&launch)
    }));
    let (status, error) = match outcome {
        Ok(Ok(status)) => (status, None),
        Ok(Err(message)) => (1, Some(message)),
        Err(panic) => {
            let message = panic_message(&panic);
            crate::host::log(&format!("engine: the engine panicked: {message}"));
            (1, Some(format!("The engine stopped: {message}")))
        }
    };
    // The start-up's own reason (a configuration the engine refused, a script
    // error the message box carried) is the whole text the host shows.
    let failure = crate::startup_progress::take_failure();
    let reason = error.or(failure);
    // One call publishes the reason and then the state: the host polls both,
    // and a state that arrived first would be shown with no reason at all.
    session.finish(status, reason);
    crate::host::log(&format!(
        "engine: the JNI session ended with {status} after {} ms",
        started.elapsed().as_millis()
    ));
}

/// A panic's text, for a log line.
fn panic_message(panic: &(dyn std::any::Any + Send)) -> String {
    panic
        .downcast_ref::<&str>()
        .map(|text| (*text).to_string())
        .or_else(|| panic.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "unknown panic".to_string())
}

/// The engine's own save directory for a game folder, or `None` when the path
/// is not one it can answer for.
///
/// The directory carries the game's stable id (`entry::stable_id`, an FNV of
/// the canonical path) and its folder name, so the host must not recompute it:
/// this is the one answer both sides share. Bounded like every JNI input: a
/// real, absolute, existing folder of a sane length, canonicalised here (the id
/// is the hash of the canonical path, so a symlinked game folder still finds
/// its own saves).
fn game_data_dir_for(game_path: &str) -> Option<String> {
    /// The longest path the platform can hand over; anything longer is not a
    /// game folder.
    const MAX_PATH: usize = 4096;
    if game_path.is_empty() || game_path.len() > MAX_PATH || game_path.contains('\0') {
        return None;
    }
    let path = Path::new(game_path);
    if !path.is_absolute() {
        return None;
    }
    let canonical = std::fs::canonicalize(path).ok()?;
    if !canonical.is_dir() {
        return None;
    }
    let dir = susanoo_core::engine::game_data_dir(&canonical);
    dir.to_str().map(str::to_owned)
}

/* ---- input, from the JNI calls ------------------------------------------ */

/// The engine's modifier mask for an Android `KeyEvent.getMetaState()`.
///
/// The mask is the engine's own (`window.rs`'s `MKXPZ_MOD_*`), which the event
/// loop reads to tell a fullscreen toggle and a text shortcut from a key the
/// game gets.
fn modifier_mask(meta_state: i32) -> i32 {
    /// `KeyEvent.META_SHIFT_ON`, `META_ALT_ON`, `META_CTRL_ON`, `META_META_ON`.
    const SHIFT: i32 = 0x1;
    const ALT: i32 = 0x2;
    const CTRL: i32 = 0x1000;
    const META: i32 = 0x10000;
    /// `window.rs`'s private `MKXPZ_MOD_LCTRL` and `MKXPZ_MOD_LGUI`.
    const MOD_LCTRL: i32 = 4;
    const MOD_LGUI: i32 = 64;

    let mut mask = 0;
    if meta_state & SHIFT != 0 {
        mask |= window::MOD_LSHIFT;
    }
    if meta_state & CTRL != 0 {
        mask |= MOD_LCTRL;
    }
    if meta_state & ALT != 0 {
        mask |= window::MOD_LALT;
    }
    if meta_state & META != 0 {
        mask |= MOD_LGUI;
    }
    mask
}

/// The engine's scancode for an Android `KeyEvent.getKeyCode()`, 0 when the
/// engine has none.
///
/// The numbering is USB HID usage ids (the table `susanoo-input` and the key
/// bindings use): the same numbers the engine's own key bindings store, so a
/// key the host reports is the game's key.
pub(crate) fn android_scancode(keycode: i32) -> i32 {
    match keycode {
        7 => 39,                       // Keycode0 -> Digit0
        8 => 30,                       // Keycode1 -> Digit1
        9 => 31,                       // Keycode2 -> Digit2
        10 => 32,                      // Keycode3 -> Digit3
        11 => 33,                      // Keycode4 -> Digit4
        12 => 34,                      // Keycode5 -> Digit5
        13 => 35,                      // Keycode6 -> Digit6
        14 => 36,                      // Keycode7 -> Digit7
        15 => 37,                      // Keycode8 -> Digit8
        16 => 38,                      // Keycode9 -> Digit9
        19 => 82,                      // DpadUp -> ArrowUp
        20 => 81,                      // DpadDown -> ArrowDown
        21 => 80,                      // DpadLeft -> ArrowLeft
        22 => 79,                      // DpadRight -> ArrowRight
        29..=54 => 4 + (keycode - 29), // A..Z -> KeyA..KeyZ
        55 => 54,                      // Comma -> Comma
        56 => 55,                      // Period -> Period
        57 => 226,                     // AltLeft -> AltLeft
        58 => 230,                     // AltRight -> AltRight
        59 => 225,                     // ShiftLeft -> ShiftLeft
        60 => 229,                     // ShiftRight -> ShiftRight
        61 => 43,                      // Tab -> Tab
        62 => 44,                      // Space -> Space
        66 => 40,                      // Enter -> Enter
        67 => 42,                      // Del -> Backspace
        68 => 53,                      // Grave -> Backquote
        69 => 45,                      // Minus -> Minus
        70 => 46,                      // Equals -> Equal
        71 => 47,                      // LeftBracket -> BracketLeft
        72 => 48,                      // RightBracket -> BracketRight
        73 => 49,                      // Backslash -> Backslash
        74 => 51,                      // Semicolon -> Semicolon
        75 => 52,                      // Apostrophe -> Quote
        76 => 56,                      // Slash -> Slash
        81 => 46,                      // Plus -> Equal
        92 => 75,                      // PageUp -> PageUp
        93 => 78,                      // PageDown -> PageDown
        111 => 41,                     // Escape -> Escape
        112 => 76,                     // ForwardDel -> Delete
        113 => 224,                    // CtrlLeft -> ControlLeft
        114 => 228,                    // CtrlRight -> ControlRight
        116 => 71,                     // ScrollLock -> ScrollLock
        117 => 227,                    // MetaLeft -> SuperLeft
        118 => 231,                    // MetaRight -> SuperRight
        120 => 70,                     // Sysrq -> PrintScreen
        121 => 72,                     // Break -> Pause
        122 => 74,                     // MoveHome -> Home
        123 => 77,                     // MoveEnd -> End
        124 => 73,                     // Insert -> Insert
        131 => 58,                     // F1 -> F1
        132 => 59,                     // F2 -> F2
        133 => 60,                     // F3 -> F3
        134 => 61,                     // F4 -> F4
        135 => 62,                     // F5 -> F5
        136 => 63,                     // F6 -> F6
        137 => 64,                     // F7 -> F7
        138 => 65,                     // F8 -> F8
        139 => 66,                     // F9 -> F9
        140 => 67,                     // F10 -> F10
        141 => 68,                     // F11 -> F11
        142 => 69,                     // F12 -> F12
        143 => 83,                     // NumLock -> NumLock
        144 => 98,                     // Numpad0 -> Numpad0
        145 => 89,                     // Numpad1 -> Numpad1
        146 => 90,                     // Numpad2 -> Numpad2
        147 => 91,                     // Numpad3 -> Numpad3
        148 => 92,                     // Numpad4 -> Numpad4
        149 => 93,                     // Numpad5 -> Numpad5
        150 => 94,                     // Numpad6 -> Numpad6
        151 => 95,                     // Numpad7 -> Numpad7
        152 => 96,                     // Numpad8 -> Numpad8
        153 => 97,                     // Numpad9 -> Numpad9
        154 => 84,                     // NumpadDivide -> NumpadDivide
        155 => 85,                     // NumpadMultiply -> NumpadMultiply
        156 => 86,                     // NumpadSubtract -> NumpadSubtract
        157 => 87,                     // NumpadAdd -> NumpadAdd
        158 => 99,                     // NumpadDot -> NumpadDecimal
        160 => 88,                     // NumpadEnter -> NumpadEnter
        // Android's Back is its own event, not a key (`nativeBack`).
        _ => 0,
    }
}

/// One key event for the engine's queue.
fn post_key(keycode: i32, pressed: bool, repeat: bool, meta_state: i32) -> bool {
    let scancode = android_scancode(keycode);
    if scancode == 0 {
        return false;
    }
    let mut event = MkxpzEvent::with(if pressed {
        window::KEY_DOWN
    } else {
        window::KEY_UP
    });
    event.a = scancode;
    event.c = modifier_mask(meta_state);
    event.d = i32::from(repeat);
    window::post(event);
    true
}

/// One raw engine scancode, as the host's shortcuts send it.
///
/// The numbering is USB HID usage ids — the table `susanoo-input`'s key
/// bindings use — and not Android's key codes, so a key no Android keyboard has
/// is reachable. The engine keeps one slot per scancode (`KEY_COUNT`): 0 means
/// "no key" and anything past the last slot would be dropped by the key latch,
/// so both are refused here rather than queued.
fn post_scancode(scancode: i32, pressed: bool) -> bool {
    let Ok(scancode) = u16::try_from(scancode) else {
        return false;
    };
    if usize::from(scancode) == 0 || usize::from(scancode) >= susanoo_core::key_latch::KEY_COUNT {
        return false;
    }
    let mut event = MkxpzEvent::with(if pressed {
        window::KEY_DOWN
    } else {
        window::KEY_UP
    });
    event.a = scancode.into();
    window::post(event);
    true
}

/// Committed text from the soft keyboard.
fn post_text(text: &str) -> bool {
    if text.is_empty() {
        return false;
    }
    window::post_event(&Event::Text(text.to_string()));
    true
}

/// One finger, in the surface's pixels (the engine's loop keeps the normalised
/// value and the drawable's size scales it).
fn post_touch(id: i64, phase: i32, x: f32, y: f32) -> bool {
    let (width, height) = drawable_fallback();
    if width == 0 || height == 0 {
        return false;
    }
    let kind = match phase {
        0 => window::FINGER_DOWN,
        1 => window::FINGER_MOTION,
        // An ended or cancelled pointer is the same release.
        _ => window::FINGER_UP,
    };
    let mut event = MkxpzEvent::with(kind);
    event.id = id;
    event.values[0] = f64::from(x / width as f32);
    event.values[1] = f64::from(y / height as f32);
    window::post(event);
    true
}

/// The system Back button or gesture: one engine event, whatever the platform
/// delivered. The Kotlin interface decides what Back means to it; a game with
/// its own pause menu reads the event.
fn post_back() {
    window::post_event(&Event::Back);
}

/// One physical pad button, in Android key codes.
fn post_pad_button(device: i32, keycode: i32, pressed: bool) -> bool {
    let Some(button) = crate::pad_source::android_button(u32::try_from(keycode).unwrap_or(0))
    else {
        return false;
    };
    let device = u64::try_from(device).unwrap_or(0);
    // A key only a pad has proves the device is one (its D-pad and stick are
    // its own from now on), as the window's loop learned it.
    crate::pad_source::learn(device);
    let changes = crate::pad_source::pad_button(device, button, pressed);
    let posted = !changes.events.is_empty();
    for event in changes.events {
        window::post_event(&event);
    }
    posted
}

/// One physical pad axis (`AXIS_X` or `AXIS_Y`, -1..=1), normalised here.
fn post_pad_axis(device: i32, axis: i32, value: f32) -> bool {
    let axis = match axis {
        0 => crate::controller::AXIS_LEFT_X,
        1 => crate::controller::AXIS_LEFT_Y,
        _ => return false,
    };
    if !value.is_finite() {
        return false;
    }
    let value = (value.clamp(-1.0, 1.0) * f32::from(i16::MAX)) as i16;
    let device = u64::try_from(device).unwrap_or(0);
    let changes = crate::pad_source::axis(device, axis, value);
    let posted = !changes.events.is_empty();
    for event in changes.events {
        window::post_event(&event);
    }
    posted
}

/// Lets go of everything the physical pad holds, for the engine too: a button
/// believed down across a halt would swallow its next press.
fn release_pads() {
    for event in crate::pad_source::release_all().events {
        window::post_event(&event);
    }
}

/// The app went to the background: halt the engine's threads (balanced).
fn pause_session(session: &Session) {
    if session.background.swap(true, Ordering::SeqCst) {
        return;
    }
    release_pads();
    crate::host::log("engine: the app went to the background");
    window::post_event(&Event::Background(true));
}

/// The app came back: resume the threads a background halted (balanced).
fn resume_session(session: &Session) {
    if !session.background.swap(false, Ordering::SeqCst) {
        return;
    }
    crate::host::log("engine: the app came back to the foreground");
    window::post_event(&Event::Background(false));
}

/* ---- the JNI entry points ----------------------------------------------- */

#[cfg(target_os = "android")]
mod binding {
    //! The Java boundary: `dev.susanoo.app.engine.EngineBridge`.
    //!
    //! Every entry point is panic-safe: a panic is logged and answered with
    //! the contract's failure value, never unwound into the JVM (which would
    //! abort the process) and never into the engine's Ruby frame.

    use super::*;

    use jni::objects::{Global, JObject, JString};
    use jni::refs::Reference;
    use jni::strings::JNIString;
    use jni::sys;
    use jni::{Env, EnvUnowned};

    /// Runs one JNI entry point, catching a panic before it reaches the JVM.
    fn protect<T>(fallback: T, entry: impl FnOnce() -> T) -> T {
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(entry)) {
            Ok(value) => value,
            Err(panic) => {
                crate::host::log(&format!(
                    "engine: a JNI entry point panicked: {}",
                    panic_message(&panic)
                ));
                fallback
            }
        }
    }

    /// Runs `call` with an attached environment, logging (and answering the
    /// default for) a failed call.
    fn with_env<'local, T: Default>(
        env: &mut EnvUnowned<'local>,
        call: impl FnOnce(&mut Env<'local>) -> jni::errors::Result<T>,
    ) -> T {
        env.with_env(call)
            .resolve::<jni::errors::LogErrorAndDefault>()
    }

    /// Attaches one surface on a thread of its own: the first attach opens a
    /// GPU device and blocks (see `main_surface`), and the Kotlin UI thread
    /// must not wait for a driver.
    ///
    /// The global reference keeps the Java `Surface` alive across the two
    /// threads; `ANativeWindow_fromSurface` takes the reference the renderer
    /// needs. A detach for this generation while the device opens cancels the
    /// attach in `main_surface`, so a surface the platform destroyed is never
    /// installed.
    fn queue_surface_attach(
        vm: jni::JavaVM,
        surface: Global<JObject<'static>>,
        width: u32,
        height: u32,
        generation: u64,
    ) {
        attach_started();
        let spawned = std::thread::Builder::new()
            .name("engine-surface".into())
            .spawn(move || {
                let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    // The closure takes the global reference so the Java
                    // `Surface` is released while this thread is still
                    // attached: dropping it later would attach again for the
                    // delete alone.
                    let attached =
                        vm.attach_current_thread(move |env| -> jni::errors::Result<bool> {
                            // SAFETY: `env` belongs to this thread's attachment and
                            // the surface is a global reference this closure owns.
                            Ok(unsafe {
                                crate::main_surface::attach_from_surface(
                                    env.get_raw(),
                                    surface.as_raw(),
                                    width,
                                    height,
                                    generation,
                                )
                            })
                        });
                    match attached {
                        Ok(true) => crate::host::log(&format!(
                            "engine: surface generation {generation} attached at {width}x{height}"
                        )),
                        Ok(false) => crate::host::log(&format!(
                            "engine: the renderer refused surface generation {generation}"
                        )),
                        Err(error) => crate::host::log(&format!(
                            "engine: surface generation {generation}: no JVM attachment: {error}"
                        )),
                    }
                }));
                if let Err(panic) = outcome {
                    crate::host::log(&format!(
                        "engine: the surface attach panicked: {}",
                        panic_message(&panic)
                    ));
                }
                if let Some((width, height)) = crate::main_surface::size() {
                    window::set_drawable(width, height);
                }
                attach_finished();
            });
        if let Err(error) = spawned {
            crate::host::log(&format!("engine: no surface thread: {error}"));
            attach_finished();
        }
    }

    /// A Java string's contents.
    fn java_string(env: &mut Env<'_>, value: JObject<'_>) -> jni::errors::Result<String> {
        let text = env.cast_local::<JString>(value)?;
        Ok(text.mutf8_chars(env)?.to_string())
    }

    /// The application context, kept alive for the process (used by cpal's Android
    /// audio backend through `ndk_context`).
    static CONTEXT: Mutex<Option<Global<JObject<'static>>>> = Mutex::new(None);

    /// Binds the process to the activity's `Context`.
    ///
    /// This is what makes the rest of the host work in a process no
    /// `android-activity` entry has initialised: `ndk_context` (Android audio)
    /// and `$HOME`/`$XDG_DATA_HOME` (the same saves and settings
    /// as the launcher).
    fn bind_context(env: &mut Env<'_>, context: &JObject<'_>) -> jni::errors::Result<()> {
        if CONTEXT
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .is_some()
        {
            return Ok(());
        }
        // The application context outlives any one activity; the activity is
        // the fallback when there is none.
        let application = env
            .call_method(
                context,
                JNIString::new("getApplicationContext"),
                jni::jni_sig!("()Landroid/content/Context;"),
                &[],
            )?
            .l()?;
        let application = if application.is_null() {
            // SAFETY: a local reference, still valid in this frame.
            unsafe { JObject::from_raw(env, context.as_raw()) }
        } else {
            application
        };

        // What the engine and the host keep need a reference that outlives
        // this JNI frame.
        let global = env.new_global_ref(&application)?;
        let files_dir = {
            let file = env
                .call_method(
                    &application,
                    JNIString::new("getFilesDir"),
                    jni::jni_sig!("()Ljava/io/File;"),
                    &[],
                )?
                .l()?;
            let path = env
                .call_method(
                    &file,
                    JNIString::new("getAbsolutePath"),
                    jni::jni_sig!("()Ljava/lang/String;"),
                    &[],
                )?
                .l()?;
            java_string(env, path)?
        };

        // `ndk_context` must be initialised exactly once; a process the
        // window's loop already took leaves it alone.
        let vm = env.get_java_vm()?;
        let context_raw = global.as_raw();
        // SAFETY: both pointers are live for the process (the VM's and the
        // global reference kept below).
        let already = std::panic::catch_unwind(ndk_context::android_context).is_ok();
        if !already {
            // SAFETY: the VM and the global reference live for the process.
            unsafe {
                ndk_context::initialize_android_context(vm.get_raw().cast(), context_raw.cast());
            }
        }
        *CONTEXT.lock().unwrap_or_else(|poison| poison.into_inner()) = Some(global);

        crate::host::prepare_android_storage_in(Path::new(&files_dir));
        crate::host::log(&format!("engine: bound to the app ({files_dir})"));
        Ok(())
    }

    /// `nativeCreate(context, density)`: the session handle.
    #[unsafe(no_mangle)]
    extern "system" fn Java_dev_susanoo_app_engine_EngineBridge_nativeCreate<'caller>(
        mut env: EnvUnowned<'caller>,
        _class: jni::objects::JClass<'caller>,
        context: JObject<'caller>,
        density: sys::jfloat,
    ) -> sys::jlong {
        protect(0, || {
            with_env(&mut env, |env| {
                if context.is_null() {
                    return Ok(0);
                }
                bind_context(env, &context)?;
                Ok(create_session(density))
            })
        })
    }

    /// `nativeStart(handle, gameDir, title)`.
    #[unsafe(no_mangle)]
    extern "system" fn Java_dev_susanoo_app_engine_EngineBridge_nativeStart<'caller>(
        mut env: EnvUnowned<'caller>,
        _class: jni::objects::JClass<'caller>,
        handle: sys::jlong,
        game_dir: JString<'caller>,
        title: JString<'caller>,
    ) -> sys::jint {
        protect(start::BAD_HANDLE, || {
            // A new game must not inherit the last one's companion data.
            crate::companion::clear();
            let started = with_env(&mut env, |env| -> jni::errors::Result<Option<i32>> {
                let game_dir = java_string(env, JObject::from(game_dir))?;
                let title = java_string(env, JObject::from(title))?;
                Ok(Some(start_session(handle, PathBuf::from(game_dir), title)))
            });
            // A call that never reached the engine is not an acceptance: an
            // `i32`'s default would read as `ACCEPTED`.
            started.unwrap_or(start::BAD_HANDLE)
        })
    }

    /// `nativeStop(handle)`.
    #[unsafe(no_mangle)]
    extern "system" fn Java_dev_susanoo_app_engine_EngineBridge_nativeStop<'caller>(
        _env: EnvUnowned<'caller>,
        _class: jni::objects::JClass<'caller>,
        handle: sys::jlong,
    ) {
        protect((), || {
            let _ = with_session(handle, stop_session);
        })
    }

    /// `nativeDestroy(handle)`.
    #[unsafe(no_mangle)]
    extern "system" fn Java_dev_susanoo_app_engine_EngineBridge_nativeDestroy<'caller>(
        _env: EnvUnowned<'caller>,
        _class: jni::objects::JClass<'caller>,
        handle: sys::jlong,
    ) {
        protect((), || {
            destroy_session(handle);
        })
    }

    /// `nativeScancode(handle, scancode, pressed)`: one raw USB HID key edge.
    ///
    /// The host's own shortcuts deliver a key by its engine scancode rather than
    /// by an Android key code, so a key no Android keyboard has still reaches
    /// the game exactly as the keyboard's would. Out-of-range scancodes (0, and
    /// anything the engine's key state has no slot for) are refused and change
    /// nothing.
    #[unsafe(no_mangle)]
    extern "system" fn Java_dev_susanoo_app_engine_EngineBridge_nativeScancode<'caller>(
        _env: EnvUnowned<'caller>,
        _class: jni::objects::JClass<'caller>,
        handle: sys::jlong,
        scancode: sys::jint,
        pressed: sys::jboolean,
    ) {
        protect((), || {
            if with_session(handle, |_| ()).is_some() {
                post_scancode(scancode, pressed);
            }
        })
    }

    /// `nativeGameDataDir(handle, canonicalGamePath)`: the engine's own
    /// directory for a game's saves and its per-game files, or null.
    ///
    /// The directory's name carries the game's stable id (an FNV of the
    /// canonical path), so only the engine can answer it: the host reads a
    /// game's own files from here instead of recomputing the id. The path must
    /// be absolute and name an existing folder; anything else (a relative path,
    /// a missing folder, a path too long for the platform) answers null.
    #[unsafe(no_mangle)]
    extern "system" fn Java_dev_susanoo_app_engine_EngineBridge_nativeGameDataDir<'caller>(
        mut env: EnvUnowned<'caller>,
        _class: jni::objects::JClass<'caller>,
        handle: sys::jlong,
        game_path: JString<'caller>,
    ) -> JObject<'caller> {
        protect(JObject::null(), || {
            if with_session(handle, |_| ()).is_none() {
                return JObject::null();
            }
            let path = with_env(&mut env, |env| java_string(env, JObject::from(game_path)));
            let Some(dir) = game_data_dir_for(&path) else {
                return JObject::null();
            };
            with_env(&mut env, |env| Ok(JObject::from(env.new_string(dir)?)))
        })
    }

    /// `nativePause(handle)`: the app is going to the background.
    #[unsafe(no_mangle)]
    extern "system" fn Java_dev_susanoo_app_engine_EngineBridge_nativePause<'caller>(
        _env: EnvUnowned<'caller>,
        _class: jni::objects::JClass<'caller>,
        handle: sys::jlong,
    ) {
        protect((), || {
            let _ = with_session(handle, pause_session);
        })
    }

    /// `nativeResume(handle)`: the app is back.
    #[unsafe(no_mangle)]
    extern "system" fn Java_dev_susanoo_app_engine_EngineBridge_nativeResume<'caller>(
        _env: EnvUnowned<'caller>,
        _class: jni::objects::JClass<'caller>,
        handle: sys::jlong,
    ) {
        protect((), || {
            let _ = with_session(handle, resume_session);
        })
    }

    /// `nativeFocus(handle, focused)`.
    #[unsafe(no_mangle)]
    extern "system" fn Java_dev_susanoo_app_engine_EngineBridge_nativeFocus<'caller>(
        _env: EnvUnowned<'caller>,
        _class: jni::objects::JClass<'caller>,
        handle: sys::jlong,
        focused: sys::jboolean,
    ) {
        protect((), || {
            if with_session(handle, |_| ()).is_none() {
                return;
            }
            window::post_event(&Event::Focus(focused));
            if !focused {
                release_pads();
            }
        })
    }

    /// `nativeResize(handle, width, height, generation)`.
    ///
    /// The drawable changes only for the generation the platform announced: a
    /// `surfaceChanged` that arrives after the surface was replaced must not
    /// move the new picture. `main_surface` remembers a resize that overtakes
    /// its attach and installs the surface at that size.
    #[unsafe(no_mangle)]
    extern "system" fn Java_dev_susanoo_app_engine_EngineBridge_nativeResize<'caller>(
        _env: EnvUnowned<'caller>,
        _class: jni::objects::JClass<'caller>,
        handle: sys::jlong,
        width: sys::jint,
        height: sys::jint,
        generation: sys::jlong,
    ) -> sys::jint {
        protect(resized::BAD_HANDLE, || {
            if with_session(handle, |_| ()).is_none() {
                return resized::BAD_HANDLE;
            }
            let (Ok(width), Ok(height)) = (u32::try_from(width), u32::try_from(height)) else {
                return resized::IGNORED;
            };
            let generation = u64::try_from(generation).unwrap_or(0);
            let applied = {
                let mut book = surface_book();
                if generation == 0 && book.generation == 0 {
                    // The provisional size before a surface exists.
                    book.width = width;
                    book.height = height;
                    true
                } else {
                    book.resize(generation, width, height)
                }
            };
            if !applied {
                return resized::IGNORED;
            }
            let _ = crate::main_surface::resize(generation, width, height);
            window::set_drawable(width, height);
            resized::APPLIED
        })
    }

    /// `nativeSetGamePaused(handle, paused)`: the player's own pause, beside
    /// the app's lifecycle halt (a Compose menu, the pad).
    #[unsafe(no_mangle)]
    extern "system" fn Java_dev_susanoo_app_engine_EngineBridge_nativeSetGamePaused<'caller>(
        _env: EnvUnowned<'caller>,
        _class: jni::objects::JClass<'caller>,
        handle: sys::jlong,
        paused: sys::jboolean,
    ) {
        protect((), || {
            if with_session(handle, |_| ()).is_some() {
                crate::pause::set_host_pause(paused);
            }
        })
    }

    /// `nativeSetSpeed(handle, multiplier)`.
    #[unsafe(no_mangle)]
    extern "system" fn Java_dev_susanoo_app_engine_EngineBridge_nativeSetSpeed<'caller>(
        _env: EnvUnowned<'caller>,
        _class: jni::objects::JClass<'caller>,
        handle: sys::jlong,
        multiplier: sys::jfloat,
    ) {
        protect((), || {
            if with_session(handle, |_| ()).is_none() {
                return;
            }
            if multiplier.is_finite() && multiplier > 0.0 {
                crate::engine::set_speed(multiplier);
            }
        })
    }

    /// `nativeKey(handle, keyCode, pressed, repeat, metaState)`.
    #[unsafe(no_mangle)]
    extern "system" fn Java_dev_susanoo_app_engine_EngineBridge_nativeKey<'caller>(
        _env: EnvUnowned<'caller>,
        _class: jni::objects::JClass<'caller>,
        handle: sys::jlong,
        keycode: sys::jint,
        pressed: sys::jboolean,
        repeat: sys::jboolean,
        meta_state: sys::jint,
    ) {
        protect((), || {
            if with_session(handle, |_| ()).is_some() {
                post_key(keycode, pressed, repeat, meta_state);
            }
        })
    }

    /// `nativeText(handle, text)`.
    #[unsafe(no_mangle)]
    extern "system" fn Java_dev_susanoo_app_engine_EngineBridge_nativeText<'caller>(
        mut env: EnvUnowned<'caller>,
        _class: jni::objects::JClass<'caller>,
        handle: sys::jlong,
        text: JString<'caller>,
    ) {
        protect((), || {
            if with_session(handle, |_| ()).is_none() {
                return;
            }
            let text = with_env(&mut env, |env| java_string(env, JObject::from(text)));
            post_text(&text);
        })
    }

    /// `nativeTouch(handle, id, phase, x, y)`.
    #[unsafe(no_mangle)]
    extern "system" fn Java_dev_susanoo_app_engine_EngineBridge_nativeTouch<'caller>(
        _env: EnvUnowned<'caller>,
        _class: jni::objects::JClass<'caller>,
        handle: sys::jlong,
        id: sys::jlong,
        phase: sys::jint,
        x: sys::jfloat,
        y: sys::jfloat,
    ) {
        protect((), || {
            if with_session(handle, |_| ()).is_some() {
                post_touch(id, phase, x, y);
            }
        })
    }

    /// `nativeBack(handle)`.
    #[unsafe(no_mangle)]
    extern "system" fn Java_dev_susanoo_app_engine_EngineBridge_nativeBack<'caller>(
        _env: EnvUnowned<'caller>,
        _class: jni::objects::JClass<'caller>,
        handle: sys::jlong,
    ) {
        protect((), || {
            if with_session(handle, |_| ()).is_some() {
                post_back();
            }
        })
    }

    /// `nativePadButton(handle, deviceId, keyCode, pressed)`.
    #[unsafe(no_mangle)]
    extern "system" fn Java_dev_susanoo_app_engine_EngineBridge_nativePadButton<'caller>(
        _env: EnvUnowned<'caller>,
        _class: jni::objects::JClass<'caller>,
        handle: sys::jlong,
        device: sys::jint,
        keycode: sys::jint,
        pressed: sys::jboolean,
    ) {
        protect((), || {
            if with_session(handle, |_| ()).is_some() {
                post_pad_button(device, keycode, pressed);
            }
        })
    }

    /// `nativePadAxis(handle, deviceId, axis, value)`.
    #[unsafe(no_mangle)]
    extern "system" fn Java_dev_susanoo_app_engine_EngineBridge_nativePadAxis<'caller>(
        _env: EnvUnowned<'caller>,
        _class: jni::objects::JClass<'caller>,
        handle: sys::jlong,
        device: sys::jint,
        axis: sys::jint,
        value: sys::jfloat,
    ) {
        protect((), || {
            if with_session(handle, |_| ()).is_some() {
                post_pad_axis(device, axis, value);
            }
        })
    }

    /// `nativePadAdded(handle, deviceId, name, sources)`.
    ///
    /// The platform's input device listener saw a device appear. A mask that is
    /// not a pad's (a keyboard, a touchscreen, the platform's own virtual
    /// devices — `InputDevice.getSources()`) is refused and changes nothing;
    /// a pad is remembered by its device id, named for the host and announced
    /// to the engine once, so its D-pad and stick are its own from the first
    /// event.
    #[unsafe(no_mangle)]
    extern "system" fn Java_dev_susanoo_app_engine_EngineBridge_nativePadAdded<'caller>(
        mut env: EnvUnowned<'caller>,
        _class: jni::objects::JClass<'caller>,
        handle: sys::jlong,
        device: sys::jint,
        name: JString<'caller>,
        sources: sys::jint,
    ) {
        protect((), || {
            if with_session(handle, |_| ()).is_none() {
                return;
            }
            let name = with_env(&mut env, |env| java_string(env, JObject::from(name)));
            crate::pad_source::device_added(device, &name, sources);
        })
    }

    /// `nativePadRemoved(handle, deviceId)`.
    ///
    /// The device went away: everything it and its peers held is let go on the
    /// engine's input path (a button believed down across a disconnect would
    /// swallow its next press), and the engine is told once the last pad is
    /// gone. An unknown device changes nothing.
    #[unsafe(no_mangle)]
    extern "system" fn Java_dev_susanoo_app_engine_EngineBridge_nativePadRemoved<'caller>(
        _env: EnvUnowned<'caller>,
        _class: jni::objects::JClass<'caller>,
        handle: sys::jlong,
        device: sys::jint,
    ) {
        protect((), || {
            if with_session(handle, |_| ()).is_some() {
                crate::pad_source::device_removed(device);
            }
        })
    }

    /// `nativeState(handle)`.
    #[unsafe(no_mangle)]
    extern "system" fn Java_dev_susanoo_app_engine_EngineBridge_nativeState<'caller>(
        _env: EnvUnowned<'caller>,
        _class: jni::objects::JClass<'caller>,
        handle: sys::jlong,
    ) -> sys::jint {
        protect(-1, || with_session(handle, Session::state).unwrap_or(-1))
    }

    /// `nativeStage(handle)`.
    #[unsafe(no_mangle)]
    extern "system" fn Java_dev_susanoo_app_engine_EngineBridge_nativeStage<'caller>(
        _env: EnvUnowned<'caller>,
        _class: jni::objects::JClass<'caller>,
        handle: sys::jlong,
    ) -> sys::jint {
        protect(-1, || {
            if with_session(handle, |_| ()).is_none() {
                return -1;
            }
            match crate::startup_progress::stage() {
                Stage::Idle => stage_code::IDLE,
                Stage::Sounds => stage_code::SOUNDS,
                Stage::Files => stage_code::FILES,
                Stage::Fonts => stage_code::FONTS,
                Stage::Engine => stage_code::ENGINE,
                Stage::Running => stage_code::RUNNING,
            }
        })
    }

    /// `nativeStageText(handle)`: the start-up's line, for a Compose splash.
    #[unsafe(no_mangle)]
    extern "system" fn Java_dev_susanoo_app_engine_EngineBridge_nativeStageText<'caller>(
        mut env: EnvUnowned<'caller>,
        _class: jni::objects::JClass<'caller>,
        handle: sys::jlong,
    ) -> JObject<'caller> {
        protect(JObject::null(), || {
            if with_session(handle, |_| ()).is_none() {
                return JObject::null();
            }
            let text = crate::startup_progress::text();
            with_env(&mut env, |env| Ok(JObject::from(env.new_string(text)?)))
        })
    }

    /// `nativeExitCode(handle)`.
    #[unsafe(no_mangle)]
    extern "system" fn Java_dev_susanoo_app_engine_EngineBridge_nativeExitCode<'caller>(
        _env: EnvUnowned<'caller>,
        _class: jni::objects::JClass<'caller>,
        handle: sys::jlong,
    ) -> sys::jint {
        protect(-1, || {
            with_session(handle, |session| session.exit_code.load(Ordering::SeqCst)).unwrap_or(-1)
        })
    }

    /// `nativeTakeError(handle)`: the run's fatal reason, or its next
    /// undisplayed message box.
    ///
    /// The fatal reason is part of the terminal state and is answered on every
    /// poll while the run is FAILED: the host asks on a timer, and a reason the
    /// first poll consumed would leave the failure on screen with no text. A
    /// message box is an event and is taken once; it is shown only while the
    /// run has no fatal reason.
    #[unsafe(no_mangle)]
    extern "system" fn Java_dev_susanoo_app_engine_EngineBridge_nativeTakeError<'caller>(
        mut env: EnvUnowned<'caller>,
        _class: jni::objects::JClass<'caller>,
        handle: sys::jlong,
    ) -> JObject<'caller> {
        protect(JObject::null(), || {
            let session = {
                let sessions = sessions();
                let Some(session) = sessions.get(&handle).cloned() else {
                    return JObject::null();
                };
                session
            };
            let Some(message) = session.take_error() else {
                return JObject::null();
            };
            with_env(&mut env, |env| Ok(JObject::from(env.new_string(message)?)))
        })
    }

    /// `nativeFirstFramePresented(handle)`: the presenter's own answer that a
    /// frame of the game reached the surface (a swapchain image was acquired
    /// and presented), not merely that the engine composed one.
    #[unsafe(no_mangle)]
    extern "system" fn Java_dev_susanoo_app_engine_EngineBridge_nativeFirstFramePresented<
        'caller,
    >(
        _env: EnvUnowned<'caller>,
        _class: jni::objects::JClass<'caller>,
        handle: sys::jlong,
    ) -> sys::jboolean {
        protect(false, || {
            if with_session(handle, |_| ()).is_none() {
                return false;
            }
            crate::render::game_presented()
        })
    }

    /// `nativePollIme(handle)`: -1 none, 0 hide, 1 show.
    #[unsafe(no_mangle)]
    extern "system" fn Java_dev_susanoo_app_engine_EngineBridge_nativePollIme<'caller>(
        _env: EnvUnowned<'caller>,
        _class: jni::objects::JClass<'caller>,
        handle: sys::jlong,
    ) -> sys::jint {
        protect(-1, || {
            if with_session(handle, |_| ()).is_none() {
                return -1;
            }
            window::take_ime_request()
        })
    }

    /// `nativePollKeepScreenOn(handle)`.
    #[unsafe(no_mangle)]
    extern "system" fn Java_dev_susanoo_app_engine_EngineBridge_nativePollKeepScreenOn<'caller>(
        _env: EnvUnowned<'caller>,
        _class: jni::objects::JClass<'caller>,
        handle: sys::jlong,
    ) -> sys::jboolean {
        protect(false, || {
            if with_session(handle, |_| ()).is_none() {
                return false;
            }
            window::take_screen_on()
        })
    }

    /// `nativePollFullscreen(handle)`.
    #[unsafe(no_mangle)]
    extern "system" fn Java_dev_susanoo_app_engine_EngineBridge_nativePollFullscreen<'caller>(
        _env: EnvUnowned<'caller>,
        _class: jni::objects::JClass<'caller>,
        handle: sys::jlong,
    ) -> sys::jboolean {
        protect(false, || {
            if with_session(handle, |_| ()).is_none() {
                return false;
            }
            window::take_fullscreen() != 0
        })
    }

    /// `nativePollCompanion(handle)`: the game's newest snapshot as JSON, or
    /// null when it has published none since the last run started.
    ///
    /// Read-only: the engine keeps the JSON the game handed it, and the host
    /// decodes it for the second screen. Polling it never touches the game.
    #[unsafe(no_mangle)]
    extern "system" fn Java_dev_susanoo_app_engine_EngineBridge_nativePollCompanion<'caller>(
        mut env: EnvUnowned<'caller>,
        _class: jni::objects::JClass<'caller>,
        handle: sys::jlong,
    ) -> JObject<'caller> {
        protect(JObject::null(), || {
            if with_session(handle, |_| ()).is_none() {
                return JObject::null();
            }
            let Some((_, json)) = crate::companion::latest() else {
                return JObject::null();
            };
            with_env(&mut env, |env| Ok(JObject::from(env.new_string(json)?)))
        })
    }

    /// `nativeCompanionAction(handle, kind, index)`: the panel answered the
    /// battle question the game is waiting on ("command" or "move").
    ///
    /// Answers whether a game was actually waiting: a tap that arrives after the
    /// battle moved on must not queue a command for the next turn.
    #[unsafe(no_mangle)]
    extern "system" fn Java_dev_susanoo_app_engine_EngineBridge_nativeCompanionAction<'caller>(
        mut env: EnvUnowned<'caller>,
        _class: jni::objects::JClass<'caller>,
        handle: sys::jlong,
        kind: JString<'caller>,
        index: sys::jint,
    ) -> sys::jboolean {
        protect(false, || {
            if with_session(handle, |_| ()).is_none() {
                return false;
            }
            with_env(&mut env, |env| -> jni::errors::Result<bool> {
                let kind = java_string(env, JObject::from(kind))?;
                Ok(crate::companion::set_action(&kind, index))
            })
        })
    }

    /// `nativeMessageDismissed(handle)`: reserved. A box raised in this mode
    /// never blocks the engine, so there is nothing to dismiss.
    #[unsafe(no_mangle)]
    extern "system" fn Java_dev_susanoo_app_engine_EngineBridge_nativeMessageDismissed<'caller>(
        _env: EnvUnowned<'caller>,
        _class: jni::objects::JClass<'caller>,
        _handle: sys::jlong,
    ) {
    }

    /// `nativeSurface(handle, surface, width, height, generation)`.
    ///
    /// The attach itself blocks while the renderer proves a backend can
    /// present on the window, so it runs on a thread of its own: the Kotlin UI
    /// thread only hands the surface over. `main_surface` raises the platform
    /// window's reference from this call's JNI frame, so a global reference is
    /// made here and the worker attaches to the VM for its own environment.
    #[unsafe(no_mangle)]
    extern "system" fn Java_dev_susanoo_app_engine_EngineBridge_nativeSurface<'caller>(
        mut env: EnvUnowned<'caller>,
        _class: jni::objects::JClass<'caller>,
        handle: sys::jlong,
        surface: JObject<'caller>,
        width: sys::jint,
        height: sys::jint,
        generation: sys::jlong,
    ) -> sys::jint {
        protect(surface::REJECTED, || {
            if with_session(handle, |_| ()).is_none() || surface.is_null() {
                return surface::REJECTED;
            }
            let (Ok(width), Ok(height)) = (u32::try_from(width), u32::try_from(height)) else {
                return surface::REJECTED;
            };
            if width == 0 || height == 0 {
                return surface::REJECTED;
            }
            // `main_surface` treats 0 as "nothing attached", so a surface
            // generation starts at 1 and only ever grows.
            let generation = match u64::try_from(generation) {
                Ok(generation) if generation > 0 => generation,
                _ => return surface::REJECTED,
            };
            if !surface_book().attach(generation, width, height) {
                crate::host::log(&format!(
                    "engine: surface generation {generation} is older than the current one"
                ));
                return surface::REJECTED;
            }
            // The engine's layout follows the announced surface at once; the
            // picture follows when the renderer has taken it.
            window::set_drawable(width, height);
            let queued = with_env(&mut env, |env| -> jni::errors::Result<bool> {
                let vm = env.get_java_vm()?;
                let surface = env.new_global_ref(&surface)?;
                queue_surface_attach(vm, surface, width, height, generation);
                Ok(true)
            });
            if queued {
                surface::ACCEPTED
            } else {
                surface::REJECTED
            }
        })
    }

    /// `nativeSurfaceGone(handle, generation)`.
    ///
    /// A detach for the generation cancels an attach still in flight for it
    /// (`main_surface`'s own rule), so a surface the platform destroyed is
    /// never installed; a stale generation changes nothing.
    #[unsafe(no_mangle)]
    extern "system" fn Java_dev_susanoo_app_engine_EngineBridge_nativeSurfaceGone<'caller>(
        _env: EnvUnowned<'caller>,
        _class: jni::objects::JClass<'caller>,
        handle: sys::jlong,
        generation: sys::jlong,
    ) {
        protect((), || {
            if with_session(handle, |_| ()).is_none() {
                return;
            }
            let generation = u64::try_from(generation).unwrap_or(0);
            if surface_book().detach(generation) {
                crate::main_surface::detach(generation);
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_late_resize_or_detach_does_not_move_the_new_surface() {
        let mut book = SurfaceBook::default();
        assert!(book.attach(1, 1080, 2400));
        assert!(book.resize(1, 720, 1600));
        assert_eq!(book.size(), (720, 1600));

        // The surface was recreated: the new generation is the one that counts.
        assert!(book.attach(2, 1080, 2400));
        assert!(!book.resize(1, 100, 100), "a stale resize is ignored");
        assert!(!book.detach(1), "a stale detach is ignored");
        assert_eq!(book.size(), (1080, 2400));

        assert!(book.detach(2));
        assert_eq!(book.size(), (1080, 2400), "the engine keeps its layout");
    }

    #[test]
    fn an_older_surface_cannot_replace_a_newer_one() {
        let mut book = SurfaceBook::default();
        assert!(book.attach(4, 800, 600));
        assert!(!book.attach(3, 640, 480));
        assert_eq!(book.size(), (800, 600));
        assert!(
            book.attach(4, 800, 600),
            "the same generation may come back"
        );
    }

    #[test]
    fn a_zero_sized_surface_is_nothing() {
        let mut book = SurfaceBook::default();
        assert!(!book.attach(1, 0, 0));
        assert!(!book.attach(1, 100, 0));
        assert!(!book.resize(1, 0, 0));
        assert_eq!(book.size(), (0, 0));
        // The provisional size before any surface is generation 0.
        assert!(book.resize(0, 1080, 2400));
        assert_eq!(book.size(), (1080, 2400));
        assert!(!book.resize(1, 100, 100), "no surface announced yet");
    }

    #[test]
    fn a_session_starts_once_and_reports_what_it_is_doing() {
        let session = Session::new();
        assert_eq!(session.state_at(false), state::CREATED);
        assert!(session.claim().is_ok());
        assert_eq!(session.claim(), Err(start::ALREADY_STARTED));
        assert_eq!(session.state_at(false), state::STARTING);
        assert_eq!(session.state_at(true), state::RUNNING);
        session.finish(0, None);
        assert_eq!(session.state_at(true), state::ENDED);
        assert_eq!(session.exit_code.load(Ordering::SeqCst), 0);
        assert!(session.take_error().is_none(), "a clean end has no reason");

        let failed = Session::new();
        failed.claim().expect("the first start");
        failed.finish(1, Some("boom".to_string()));
        assert_eq!(failed.state_at(false), state::FAILED);
        assert_eq!(failed.take_error().as_deref(), Some("boom"));
    }

    /// The run's fatal reason as the engine reports it for the invalid
    /// Game.ini-only fixture: the whole text, not the 31-byte copy the message
    /// box carries.
    const CAUSE: &str = "Unable to load scripts from 'Data/Scripts.rxdata'";

    #[test]
    fn a_failed_run_keeps_its_reason_for_every_poll() {
        let session = Session::new();
        session.claim().expect("the first start");
        // A box that ended the run before its first frame: status 0, a cause.
        session.finish(0, Some(CAUSE.to_string()));

        assert_eq!(
            session.state_at(false),
            state::FAILED,
            "a start-up that never reached a frame failed"
        );
        assert_eq!(session.exit_code.load(Ordering::SeqCst), 0);
        // The host polls on a timer: every poll asks again, and the reason is
        // still there. (It used to be taken once, so the second poll answered
        // nothing and the overlay said "the engine reported no reason".)
        for poll in 0..5 {
            assert_eq!(
                session.take_error().as_deref(),
                Some(CAUSE),
                "poll {poll} lost the reason"
            );
        }
    }

    #[test]
    fn the_terminal_state_is_never_visible_without_its_reason() {
        let session = std::sync::Arc::new(Session::new());
        session.claim().expect("the first start");
        let reader = std::sync::Arc::clone(&session);
        let reader_cause = CAUSE.to_string();
        let poller = std::thread::spawn(move || {
            let started = std::time::Instant::now();
            let mut polls = 0u32;
            loop {
                if reader.state_at(false) == state::FAILED {
                    assert_eq!(
                        reader.take_error().as_deref(),
                        Some(reader_cause.as_str()),
                        "the state said FAILED and the reason was not published yet"
                    );
                    return polls;
                }
                polls += 1;
                if started.elapsed() > std::time::Duration::from_secs(5) {
                    return polls;
                }
            }
        });
        std::thread::sleep(std::time::Duration::from_millis(5));
        session.finish(1, Some(CAUSE.to_string()));
        let polls = poller.join().expect("the polling thread");
        assert!(polls > 0, "the poller ran while the run was starting");
        assert_eq!(session.state_at(false), state::FAILED);
    }

    #[test]
    fn a_box_that_ends_the_run_is_the_cause_not_a_second_message() {
        let _guard = crate::test_lock::the_shared_state();
        window::clear_events();
        window::clear_messages();

        // What the engine queues while the box is up: the event's 31 bytes.
        window::show_message("Ui Fixture Beta", "Unable to load scripts from 'Da");
        let session = Session::new();
        session.claim().expect("the first start");
        session.finish(0, Some(CAUSE.to_string()));

        assert_eq!(session.state_at(false), state::FAILED);
        // The whole cause is what the host shows, every time...
        for _ in 0..3 {
            assert_eq!(session.take_error().as_deref(), Some(CAUSE));
        }
        // ...and the truncated copy the box queued is gone, so it can never
        // overwrite the cause with half a sentence.
        assert!(
            window::take_message().is_none(),
            "the box's truncated text is not shown next to the cause"
        );
        window::clear_events();
    }

    #[test]
    fn a_preparation_failure_is_a_terminal_reason_and_does_not_spend_the_run() {
        let _guard = crate::test_lock::the_shared_state();
        let missing = PathBuf::from("/nonexistent/susanoo-engine-only/missing-game");

        // Two sessions, as the host makes after a failed start (one start per
        // session): the second must be refused for the same real reason, not
        // with ALREADY_RAN — preparing a launch that does not exist must not
        // spend the process's one engine run.
        let mut session = None;
        for attempt in 0..2 {
            let id = create_session(2.0);
            assert_eq!(
                start_session(id, missing.clone(), "Missing".to_string()),
                start::PREPARATION_FAILED,
                "attempt {attempt}"
            );
            let current = sessions()
                .get(&id)
                .cloned()
                .expect("the session is still there");
            assert_eq!(current.state_at(false), state::FAILED);
            destroy_session(id);
            assert!(sessions().get(&id).is_none());
            session = Some(current);
        }
        let session = session.expect("two attempts");
        let reason = session
            .take_error()
            .expect("a preparation failure has a reason");
        assert!(
            reason.contains("game folder does not exist"),
            "the reason names the real problem: {reason}"
        );
        assert!(reason.contains("missing-game"), "{reason}");
        assert_eq!(
            session.take_error().as_deref(),
            Some(reason.as_str()),
            "the reason survives the host's next poll"
        );
    }

    #[test]
    fn a_raw_scancode_is_bounded_to_the_engines_key_state() {
        window::clear_events();
        assert!(post_scancode(susanoo_input::scancode::D.into(), true));
        let event = window::wait_event(0).expect("the key was queued");
        assert_eq!(event.kind, window::KEY_DOWN);
        assert_eq!(event.a, i32::from(susanoo_input::scancode::D));

        // Out of the engine's key state: refused, and nothing is queued.
        window::clear_events();
        for bad in [0, -1, i32::from(i16::MIN), 512, 100_000] {
            assert!(!post_scancode(bad, true), "{bad} is not a scancode");
        }
        assert!(window::wait_event(0).is_none());
        // The last slot is a real one; the first is not.
        assert!(post_scancode(511, false));
        assert_eq!(window::wait_event(0).map(|event| event.a), Some(511));
        assert!(!post_scancode(512, false));
        window::clear_events();
    }

    #[test]
    fn a_games_save_directory_is_the_engines_own_answer() {
        let dir = std::env::temp_dir().join(format!(
            "susanoo-jni-data-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let game = dir.join("My Game");
        std::fs::create_dir_all(&game).unwrap();

        let answer = game_data_dir_for(game.to_str().unwrap()).expect("a real game folder");
        let expected = susanoo_core::engine::game_data_dir(&game);
        assert_eq!(Path::new(&answer), expected);
        assert_eq!(
            Path::new(&answer).parent().and_then(Path::file_name),
            Some(std::ffi::OsStr::new("saves")),
            "{answer} is the engine's own saves directory"
        );

        // Bounded: no relative path, no missing folder, no empty name.
        assert!(game_data_dir_for("relative/game").is_none());
        assert!(game_data_dir_for("").is_none());
        assert!(game_data_dir_for(dir.join("missing").to_str().unwrap()).is_none());
        let long = format!("/{}", "a".repeat(5000));
        assert!(game_data_dir_for(&long).is_none());

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn an_android_key_becomes_the_engines_own_scancode() {
        // A, Z and the digits are contiguous in both tables.
        assert_eq!(android_scancode(29), 4);
        assert_eq!(android_scancode(54), 29);
        assert_eq!(android_scancode(7), 39);
        assert_eq!(android_scancode(66), 40, "Enter");
        assert_eq!(android_scancode(111), 41, "Escape, the menu's key");
        assert_eq!(android_scancode(131), 58, "F1");
        // Back has its own event and is not a key.
        assert_eq!(android_scancode(4), 0);
        // A key the engine has no scancode for is not invented.
        assert_eq!(android_scancode(1_000_000), 0);
    }

    #[test]
    fn a_meta_state_becomes_the_engines_modifier_mask() {
        assert_eq!(modifier_mask(0), 0);
        assert_eq!(modifier_mask(0x1), window::MOD_LSHIFT);
        assert_eq!(modifier_mask(0x2), window::MOD_LALT);
        // Shift+Alt is what the fullscreen toggle wants.
        assert_eq!(modifier_mask(0x3), window::MOD_LSHIFT | window::MOD_LALT);
    }
}
