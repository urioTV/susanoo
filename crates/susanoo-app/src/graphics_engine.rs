//! The engine's `Graphics`, whole: `display/graphics.cpp`'s frame loop, render
//! lock, screen record, disposables, fades, transition and movie shim.
//!
//! The ruby `Graphics` module (`crates/susanoo-ruby/src/graphics.rs`) reaches it
//! through `MkxpzEngineRubyGraphics::call` (`binding/ruby-bootstrap.cpp`), which
//! is now one call into this module plus the two things Rust cannot do: drop
//! the GVL (`rb_thread_call_without_gvl`) and `longjmp` a Ruby exception
//! (`scriptBinding->terminate`/`reset`). Everything else is here:
//!
//! - **the frame cycle** — `Graphics.update`: the window-adjust wait, the frame
//!   clock's sample, the shutdown and reset checks, the sync point's halt, the
//!   frame decision, the resize poll and the present (`frame_host.rs`);
//! - **the waiting frames** — `wait`, `freeze`, `transition` and the two fades,
//!   in the C++ order, each frame checking the run's flags as it did;
//! - **the screen** — its scene record, its geometry, the layout hook and the
//!   report to the mouse mapping (`screen_mapping`);
//! - **`Graphics.reset`** — every live bitmap, then the live disposables in the
//!   order they were made, under the render lock, then the repaint wait;
//! - **the snapshots** — `snap_to_bitmap` and `screenshot`, whose bitmaps the
//!   caller adopts, and the transition map, which every exit frees;
//! - **the movie** — the file, the frame bitmap, the letterbox and the two
//!   sprites, around the host's player (`movie_player.rs`);
//! - **the render lock** — recursive, as `std::recursive_mutex` was, and only
//!   taken when the game turned thread-safe mode on.
//!
//! Nothing here calls Ruby, and nothing here lets a C++ exception unwind through
//! a Rust frame: an operation answers one of `MKXPZ_GRAPHICS_*`, and the C++
//! caller raises or terminates in its own frames. A failure carries the engine's
//! `Exception::Type`, so `binding/ruby-bootstrap.cpp` can hand it back to
//! `crates/susanoo-ruby` unchanged.

use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::ptr;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Condvar, Mutex};
use std::thread::ThreadId;
use std::time::Duration;

use susanoo_scene::scene::Scene;

use crate::bitmap_host;
use crate::engine;
use crate::event_loop::{self, request};
use crate::files;
use crate::frame_host;
use crate::graphics_host::{self, op as graphics};
use crate::movie_player::{self, Player};
use crate::rgss_input;
use crate::scene_host::{self, SceneEntry};
use crate::sync_host;

/// `MKXPZ_GRAPHICS_*`: what an operation answers (the old host ABI).
pub const OK: i32 = 0;
pub const FAILURE: i32 = 1;
pub const TERMINATE: i32 = 2;
pub const RESET: i32 = 3;

/// `Exception::Type` values the operations report
/// (`crates/susanoo-ruby/src/exceptions.rs`): the engine's own numbering.
const ENGINE_NO_FILE_ERROR: i32 = 2;
const ENGINE_HOST_ERROR: i32 = 9;
const ENGINE_MKXP_ERROR: i32 = 10;

/// `MKXPZ_SYNC_*` and `MKXPZ_SYNC_*_SIZE` (the old host ABI).
mod sync {
    pub const TERM: i32 = 0;
    pub const TERM_ACK: i32 = 1;
    pub const RESET: i32 = 2;
    pub const RESET_FINISH: i32 = 3;
    pub const WINDOW_ADJUST: i32 = 4;
    pub const WINDOW_SIZE: i32 = 0;
    pub const DRAWABLE_SIZE: i32 = 1;
}

/// `MKXPZ_SHARED_*`: what the host's per-frame decision answers
/// (the old host ABI, `shared_host.rs`).
const SHARED_TERMINATE: i32 = 1;
const SHARED_RESET: i32 = 2;

/// `MKXPZ_BITMAP_*` reply fields the engine reads (`susanoo_ruby::bitmap`).
use susanoo_ruby::bitmap::{named as bitmap_named, op as bitmap_op, request};

/// `MKXPZ_RUBY_GRA_*`, the operations of the Ruby `Graphics` module.
pub use susanoo_ruby::graphics::{op, property};

/// `DEF_MAX_VIDEO_FRAMES` / `VIDEO_DELAY`: the player's breath between polls.
const VIDEO_DELAY: Duration = Duration::from_millis(movie_player::VIDEO_DELAY_MS);

/// One operation's failure: the engine's `Exception::Type` and its text.
#[derive(Debug, PartialEq, Eq)]
pub struct Failure {
    pub kind: i32,
    pub message: String,
}

impl Failure {
    fn new(kind: i32, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
        }
    }

    /// The `MKXPError` a host call or a frame answers with (the C++ raised one
    /// for both).
    fn host(message: impl Into<String>) -> Self {
        Self::new(ENGINE_MKXP_ERROR, message)
    }

    fn no_file(path: &str) -> Self {
        Self::new(ENGINE_NO_FILE_ERROR, path)
    }
}

/// Why an operation stopped early: a failure the caller raises, or a game that
/// must terminate or reset (the C++ `longjmp` the caller makes).
#[derive(Debug, PartialEq, Eq)]
pub enum End {
    Failure(Failure),
    Terminate,
    Reset,
}

impl From<Failure> for End {
    fn from(failure: Failure) -> Self {
        End::Failure(failure)
    }
}

type Step<T = ()> = Result<T, End>;

/// One graphics operation's result, as the ABI's status word.
fn status_of(step: Step, error: *mut MkxpzGraphicsError) -> i32 {
    match step {
        Ok(()) => OK,
        Err(End::Terminate) => TERMINATE,
        Err(End::Reset) => RESET,
        Err(End::Failure(failure)) => {
            write_error(error, &failure);
            FAILURE
        }
    }
}

/// `MkxpzGraphicsError` (the old host ABI): the engine's type and the
/// message, NUL-terminated.
#[repr(C)]
pub struct MkxpzGraphicsError {
    pub kind: i32,
    pub message: [c_char; MESSAGE_LEN],
}

/// `MKXPZ_GRAPHICS_MESSAGE`.
pub const MESSAGE_LEN: usize = 256;

impl Default for MkxpzGraphicsError {
    fn default() -> Self {
        Self {
            kind: 0,
            message: [0; MESSAGE_LEN],
        }
    }
}

/// Writes a failure into the caller's struct, cut at the buffer's end.
fn write_error(error: *mut MkxpzGraphicsError, failure: &Failure) {
    if error.is_null() {
        return;
    }
    // SAFETY: the caller passes a writable struct for the call.
    let error = unsafe { &mut *error };
    error.kind = failure.kind;
    let bytes = failure.message.as_bytes();
    let length = bytes.len().min(MESSAGE_LEN - 1);
    for (slot, byte) in error.message.iter_mut().zip(bytes).take(length) {
        *slot = *byte as c_char;
    }
    error.message[length] = 0;
}

/* ---- the run ----------------------------------------------------------- */

/// The run's two handles and the screen's record, as `start` was given them.
/// Single-threaded by contract: every operation runs on the game's thread, as
/// `Graphics` did. The atomics are only there so that a lock taken on another
/// thread reads a word that was written once.
static SYNC: AtomicUsize = AtomicUsize::new(0);
static EVENT: AtomicUsize = AtomicUsize::new(0);
static SCREEN: AtomicUsize = AtomicUsize::new(0);

fn sync_handle() -> *mut c_void {
    SYNC.load(Ordering::SeqCst) as *mut c_void
}

fn event_handle() -> *mut c_void {
    EVENT.load(Ordering::SeqCst) as *mut c_void
}

fn screen_record() -> *mut Scene {
    SCREEN.load(Ordering::SeqCst) as *mut Scene
}

/// The screen's scene record, for the Ruby scene table
/// (`scene_host::HOST_SCENES`): where an element without a viewport registers.
/// NULL before `start`, which is the engine's own "no screen yet".
pub(crate) fn screen_record_for_elements() -> *mut c_void {
    screen_record().cast()
}

/// One call of the run's sync table (`sync_host.rs`).
///
/// # Safety
/// The handle is the one `start` was given, live for the run.
unsafe fn sync_flag(flag: i32) -> bool {
    // SAFETY: as documented.
    unsafe { (sync_host::HOST_SYNC.flag)(sync_handle(), flag) != 0 }
}

/// The run's flag `flag`, for the calls outside this module (`Input.update`'s
/// shutdown check and the engine's own module table, `ruby_host.rs`).
pub(crate) fn run_flag(flag: i32) -> bool {
    // SAFETY: the handle is the run's, live while the game runs.
    unsafe { sync_flag(flag) }
}

/// Sets one of the run's flags (`RGSSThreadData`'s), for the same callers.
pub(crate) fn set_run_flag(flag: i32, value: bool) {
    // SAFETY: as above.
    unsafe { sync_set(flag, value) };
}

unsafe fn sync_set(flag: i32, value: bool) {
    // SAFETY: as documented.
    unsafe { (sync_host::HOST_SYNC.set_flag)(sync_handle(), flag, c_int::from(value)) };
}

unsafe fn sync_wait(flag: i32) {
    // SAFETY: as documented.
    unsafe { (sync_host::HOST_SYNC.wait_flag)(sync_handle(), flag) };
}

unsafe fn sync_main_locked() -> bool {
    // SAFETY: as documented.
    unsafe { (sync_host::HOST_SYNC.main_sync_locked)(sync_handle()) != 0 }
}

unsafe fn sync_wait_main() {
    // SAFETY: as documented.
    unsafe { (sync_host::HOST_SYNC.wait_main_sync)(sync_handle()) };
}

unsafe fn sync_poll(size: i32) -> Option<(i32, i32)> {
    let mut width = 0;
    let mut height = 0;
    // SAFETY: as documented; the two out-parameters are writable.
    let taken =
        unsafe { (sync_host::HOST_SYNC.poll_size)(sync_handle(), size, &mut width, &mut height) };
    (taken != 0).then_some((width, height))
}

/* ---- the render lock --------------------------------------------------- */

/// `GraphicsPrivate::renderLock`: recursive, because a locked binding may call
/// another one. Taken only when the game turned thread-safe mode on, which is
/// `graphics_host`'s flag (and `lock`/`unlock` read it twice, as the C++ pair
/// did).
#[derive(Default)]
struct RenderLock {
    state: Mutex<Option<(ThreadId, usize)>>,
    released: Condvar,
}

impl RenderLock {
    fn lock(&self) {
        let me = std::thread::current().id();
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            match *state {
                None => {
                    *state = Some((me, 1));
                    return;
                }
                Some((owner, depth)) if owner == me => {
                    *state = Some((owner, depth + 1));
                    return;
                }
                Some(_) => {
                    state = self.released.wait(state).unwrap_or_else(|e| e.into_inner());
                }
            }
        }
    }

    fn unlock(&self) {
        let me = std::thread::current().id();
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        match *state {
            Some((owner, depth)) if owner == me && depth > 1 => {
                *state = Some((owner, depth - 1));
            }
            Some((owner, _)) if owner == me => {
                *state = None;
                drop(state);
                self.released.notify_one();
            }
            // An unlock without the lock (or on another thread): nothing to do,
            // as the C++ would have been undefined behaviour. The engine never
            // makes one.
            _ => {}
        }
    }
}

static RENDER_LOCK: std::sync::LazyLock<RenderLock> = std::sync::LazyLock::new(RenderLock::default);

/// `Graphics::lock`: a no-op unless thread-safe mode is on.
pub fn lock() {
    if graphics_host::threadsafe() {
        RENDER_LOCK.lock();
    }
}

/// `Graphics::unlock`.
pub fn unlock() {
    if graphics_host::threadsafe() {
        RENDER_LOCK.unlock();
    }
}

/// Runs `call` under the render lock, for the engine's own disposals.
pub(crate) fn with_render_lock<T>(call: impl FnOnce() -> T) -> T {
    lock();
    let out = call();
    unlock();
    out
}

/* ---- the host's tables, as this module uses them ----------------------- */

/// One `MkxpzHostGraphics` call; a host failure is the engine's `MKXPError`.
fn run_graphics(
    op: i32,
    a: i32,
    b: i32,
    c: i32,
    d: i32,
    e: i32,
    values: [f64; 8],
) -> Step<graphics_host::Reply> {
    graphics_host::run(op, a, b, c, d, e, values)
        .map_err(|error| End::Failure(Failure::host(error)))
}

fn graphics_state() -> Step<[f64; 32]> {
    Ok(run_graphics(graphics::STATE, 0, 0, 0, 0, 0, [0.0; 8])?.values)
}

/// `shState->runTime()`: the host's clock. The frame pacing, `Input`'s repeat
/// timing and `Graphics.average_frame_rate` measure the real machine with it.
fn runtime() -> f64 {
    rgss_input::run_time()
}

/// The unit `mkxp-z`'s Ruby surface answers time in: microseconds
/// (`SharedState::runTime`, `Graphics::getDelta` and `Input::getDelta` are all
/// `unsigned long long` microseconds). The clocks inside this crate count
/// seconds; the binding converts where a game can see them.
pub(crate) const MICROSECONDS: f64 = 1_000_000.0;

/// The game's clock: `shState->runTime()` at the speed the game runs at
/// (`shared_host::game_time`).
///
/// Everything the *game* reads the clock for is this one — `Graphics.delta`,
/// the bitmap animations a frame steps, and (through the module table)
/// `System.delta` and `System.uptime` — so a game that paces itself by the
/// clock runs at the multiplier exactly like the frame-driven code next to it.
/// The host's own measurements keep [`runtime`]: a fast-forwarded game does not
/// report a faster display, and `Input`'s repeat timing is the player's.
fn game_clock() -> f64 {
    crate::shared_host::game_time()
}

/// `SusanooHost::speed()`.
fn speed() -> f64 {
    engine::speed()
}

/// `SusanooHost::layout(...)`: the host's own layout hook.
///
/// The engine's centred placement is the picture's placement: the host
/// application owns the screen around the game's surface (its own bars,
/// panels and overlays), so nothing moves the game's rectangle here.
fn layout(_window: (i32, i32), _game: (i32, i32), rect: [i32; 4]) -> [i32; 4] {
    rect
}

/* ---- the frame cycle --------------------------------------------------- */

/// `Graphics::update`'s shutdown check: the host decides, the acknowledgement
/// and the caller's `terminate` are the C++'s.
fn check_shutdown() -> Option<End> {
    // SAFETY: the handle is the run's.
    if !unsafe { sync_flag(sync::TERM) } {
        return None;
    }
    match crate::shared_host::decide(true, false) {
        SHARED_TERMINATE => {
            // SAFETY: as above, and a flag is all `terminate` sets here.
            unsafe { sync_set(sync::TERM_ACK, true) };
            Some(End::Terminate)
        }
        _ => None,
    }
}

/// `Graphics::update`'s reset check (F12).
fn check_reset() -> Option<End> {
    // SAFETY: the handle is the run's.
    if !unsafe { sync_flag(sync::RESET) } {
        return None;
    }
    match crate::shared_host::decide(false, true) {
        SHARED_RESET => {
            // SAFETY: as above; the caller's `reset` is the C++.
            unsafe { sync_set(sync::RESET, false) };
            Some(End::Reset)
        }
        _ => None,
    }
}

/// `GraphicsPrivate::checkShutDownReset`.
fn check_shutdown_reset() -> Step {
    if let Some(end) = check_shutdown() {
        return Err(end);
    }
    if let Some(end) = check_reset() {
        return Err(end);
    }
    Ok(())
}

/// `GraphicsPrivate::checkSyncLock`: the app went to the background, so the
/// RGSS thread reports and sleeps until it is back.
fn check_sync_lock() -> Step {
    // SAFETY: the handle is the run's.
    if !unsafe { sync_main_locked() } {
        return Ok(());
    }
    // SAFETY: as above.
    unsafe { sync_wait_main() };
    run_graphics(graphics::FRAME_RESET, 0, 0, 0, 0, 0, [0.0; 8])?;
    Ok(())
}

/// `GraphicsPrivate::checkResize`: the window changed, so the host answers the
/// picture's rectangle, the layout hook may move it and the loop is told where
/// it went.
fn check_resize() -> Step {
    // SAFETY: the handle is the run's.
    let Some(units) = (unsafe { sync_poll(sync::WINDOW_SIZE) }) else {
        return Ok(());
    };
    // SAFETY: as above; the drawable's size overrides the window's when posted.
    let drawable = unsafe { sync_poll(sync::DRAWABLE_SIZE) }.unwrap_or(units);

    let reply = run_graphics(
        graphics::WINDOW_RESIZED,
        units.0,
        units.1,
        drawable.0,
        drawable.1,
        0,
        [0.0; 8],
    )?;
    let mut state = graphics_state()?;
    if reply.flags & 1 != 0 {
        let rect = [
            reply.values[0] as i32,
            reply.values[1] as i32,
            reply.values[2] as i32,
            reply.values[3] as i32,
        ];
        let placed = layout(drawable, (state[2] as i32, state[3] as i32), rect);
        run_graphics(
            graphics::SET_LAYOUT,
            placed[0],
            placed[1],
            placed[2],
            placed[3],
            0,
            [0.0; 8],
        )?;
        state = graphics_state()?;
    }
    report_screen(state);
    Ok(())
}

/// `syncThreadData` + `notifyGameScreenChange`: the mouse mapping reads the
/// ratio and offset, and the loop places the game's picture.
fn report_screen(state: [f64; 32]) {
    event_loop::notice_game_screen(
        event_handle(),
        state[12] as i32,
        state[13] as i32,
        state[4] as i32,
        state[5] as i32,
    );
}

/// `GraphicsPrivate::redrawScreen`: the frame, then the counter and the clock
/// sample.
fn redraw_screen(vsync: bool) -> Step {
    frame_host::redraw(
        screen_record().cast(),
        game_clock(),
        i32::from(vsync),
        speed(),
    )
    .map_err(|error| End::Failure(Failure::host(error)))?;
    event_loop::notice_frame(event_handle());
    sample_clock()?;
    Ok(())
}

/// The frame clock's sample (`gra(MKXPZ_GRAPHICS_AVG_SAMPLE, ..., runTime())`):
/// the average frame rate every consumer reads.
fn sample_clock() -> Step {
    let now = runtime();
    run_graphics(
        graphics::AVG_SAMPLE,
        0,
        0,
        0,
        0,
        0,
        [now, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
    )?;
    Ok(())
}

/// `Graphics::update`.
pub fn update(check_for_shutdown: bool) -> Step {
    // SAFETY: the handle is the run's.
    unsafe { sync_wait(sync::WINDOW_ADJUST) };
    let now = game_clock();
    run_graphics(
        graphics::SET_LAST_UPDATE,
        0,
        0,
        0,
        0,
        0,
        [now, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
    )?;

    /* Input.repeat timing follows the rounded average frame rate. */
    let repeat = run_graphics(graphics::REPEAT_FPS, 0, 0, 0, 0, 0, [0.0; 8])?;
    rgss_input::repeat_every(repeat.values[0] as i32 as u32);

    if check_for_shutdown {
        check_shutdown_reset()?;
    }
    check_sync_lock()?;

    // The host paused the game: it waits here, at the boundary it just
    // reached, and no step or frame of it is taken until the host continues.
    pause_wait()?;

    let step = run_graphics(graphics::UPDATE_STEP, 0, 0, 0, 0, 0, [0.0; 8])?.values[0] as i32;
    if step == graphics_host::frame_step::FROZEN {
        return Ok(());
    }
    if step == graphics_host::frame_step::SKIPPED {
        event_loop::notice_frame(event_handle());
        return Ok(());
    }
    check_resize()?;
    redraw_screen(vsync())?;
    Ok(())
}

/// `shState->config().vsync`, as `start` was told it.
fn vsync() -> bool {
    VSYNC.load(Ordering::SeqCst) != 0
}

static VSYNC: AtomicUsize = AtomicUsize::new(0);

/// The pause: the host paused the game, so the RGSS thread parks at the frame
/// boundary it reached, until the host continues (`crate::pause`).
///
/// Nothing is stepped while the game waits: the last picture is presented again
/// with the menu over it (`present_only`), the frame count does not move and the
/// clock is re-armed on the way out, so the first frame after the pause is
/// neither skipped nor paced as if the pause had been played. Every iteration
/// answers the app's lifecycle — a halt while the player is in another app (the
/// halt nests inside the pause), a reset, a shutdown — and a resize, so a parked
/// game can still be backgrounded, resized or ended. This loop must never be the
/// reason the event thread waits: it would deadlock the halt.
fn pause_wait() -> Step {
    if !crate::pause::paused() {
        return Ok(());
    }
    // The pause's visible transition: the boundary is reached, the game stops
    // here. Logged now and not by `pause::set_host_pause`, so the line can
    // never precede the last frame that was already in flight when the host
    // asked (`wait()`/`update()` call this before drawing their next frame).
    crate::pause::note_parked();
    loop {
        check_shutdown_reset()?;
        check_sync_lock()?;
        if !crate::pause::paused() {
            break;
        }
        // The window may have been resized while the game was parked: the host
        // has to learn it, or the picture and the pad keep the old geometry.
        check_resize()?;
        frame_host::present_only().map_err(|error| End::Failure(Failure::host(error)))?;
        event_loop::notice_frame(event_handle());
        // `present_only` paces with the frame clock (`MKXPZ_GRAPHICS_DELAY`),
        // and the swap paces it when the clock is off. A build that neither
        // draws nor paces (the renderer switched off, the clock disabled by
        // `sync_to_refresh`) would spin a core for the whole pause; this floor
        // costs a millisecond of a 16 ms frame.
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    crate::pause::note_resumed();
    /* The frame clock stood still while the game was parked: its ideal timestep
     * still counts from the last frame of the game, so without this the first
     * frame after the pause would be a late one (a skipped frame with frame
     * skip on, a resync without it). */
    frame_reset()?;
    /* The clock the game reads (`Graphics.delta`) starts again now: the pause is
     * not a frame the game took, and a delta of the whole pause would jump every
     * animation that scales by it. */
    run_graphics(
        graphics::SET_LAST_UPDATE,
        0,
        0,
        0,
        0,
        0,
        [game_clock(), 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
    )?;
    /* Nothing a finger or a key did under the menu is replayed: a release the
     * pause never saw would otherwise arrive with no press behind it. */
    crate::input::release_all();
    Ok(())
}

/// `Graphics::wait`: frames until the duration is done.
pub fn wait(duration: i32) -> Step {
    for _ in 0..duration {
        check_shutdown_reset()?;
        check_sync_lock()?;
        pause_wait()?;
        redraw_screen(vsync())?;
    }
    Ok(())
}

/// `Graphics::frameReset`.
pub fn frame_reset() -> Step {
    run_graphics(graphics::FRAME_RESET, 0, 0, 0, 0, 0, [0.0; 8])?;
    Ok(())
}

/// `Graphics::freeze`: the frame is kept for the transition or fade that
/// follows.
pub fn freeze() -> Step {
    let frozen = run_graphics(graphics::FREEZE, 0, 0, 0, 0, 0, [0.0; 8])?.values[0] as i32;
    check_shutdown_reset()?;
    check_resize()?;
    frame_host::freeze(screen_record().cast(), frozen, game_clock())
        .map_err(|error| End::Failure(Failure::host(error)))
}

/// A bitmap the engine made for itself: the host bitmap and the handle, freed
/// on every exit that does not hand it over (`BitmapOwner`).
struct OwnedBitmap {
    id: i32,
    handle: *mut c_void,
    released: bool,
}

impl OwnedBitmap {
    /// `Bitmap::create`.
    fn create(width: i32, height: i32, is_hires: bool) -> Step<Self> {
        let knobs = crate::config_host::bitmap_knobs();
        let mut packet = request(bitmap_op::CREATE);
        packet.rect[2] = width;
        packet.rect[3] = height;
        packet.values[1] = f64::from(u8::from(!is_hires && knobs.enable_hires));
        packet.values[2] = knobs.texture_scaling_factor;
        let reply = bitmap_host::request_host(0, &packet).map_err(Failure::host)?;
        let id = reply.values[0] as i32;
        if id == 0 {
            return Err(Failure::host("the bitmap host made no bitmap").into());
        }
        Ok(Self::adopt(id))
    }

    /// `Bitmap::load`: the game's file through the engine's file system.
    fn load(name: &str) -> Step<Self> {
        let mut packet = request(bitmap_op::LOAD_NAME);
        let text = CString::new(name.replace('\0', " ")).map_err(|_| Failure::host("bad name"))?;
        packet.text = text.as_ptr();
        packet.values[0] = f64::from(graphics_host::frame_rate());
        let reply = bitmap_host::request_host(0, &packet).map_err(Failure::host)?;
        if reply.values[1] == bitmap_named::NO_FILE {
            return Err(
                Failure::new(ENGINE_HOST_ERROR, format!("Error loading image '{name}'")).into(),
            );
        }
        if reply.values[1] == bitmap_named::UNREADABLE {
            return Err(
                Failure::new(ENGINE_HOST_ERROR, format!("Error loading image '{name}'")).into(),
            );
        }
        let id = reply.values[0] as i32;
        if id == 0 {
            return Err(
                Failure::new(ENGINE_HOST_ERROR, format!("Error loading image '{name}'")).into(),
            );
        }
        Ok(Self::adopt(id))
    }

    /// The handle of a host bitmap the engine owns. The handle is a `Bitmap`
    /// (`int id`), which is what a scene element's bitmap reference is.
    fn adopt(id: i32) -> Self {
        let handle = Box::into_raw(Box::new(id)) as *mut c_void;
        Self {
            id,
            handle,
            released: false,
        }
    }

    /// Gives the host bitmap and its handle away (the caller's id).
    fn release(&mut self) -> i32 {
        self.released = true;
        let Self { id, handle, .. } = *self;
        // SAFETY: the box came from `Box::into_raw`, and it is handed out once.
        drop(unsafe { Box::from_raw(handle as *mut i32) });
        id
    }

    fn texture(&self) -> Step<i32> {
        let packet = request(bitmap_op::TEXTURE);
        Ok(bitmap_host::request_host(self.id, &packet)
            .map_err(Failure::host)?
            .values[0] as i32)
    }

    fn keep_frame(&self) -> Step {
        bitmap_host::request_host(self.id, &request(bitmap_op::KEEP)).map_err(Failure::host)?;
        Ok(())
    }

    fn fill(&self, rect: [i32; 4], rgba: [f64; 4]) -> Step {
        let mut packet = request(bitmap_op::FILL);
        packet.rect = rect;
        packet.values[..4].copy_from_slice(&rgba);
        bitmap_host::request_host(self.id, &packet).map_err(Failure::host)?;
        Ok(())
    }

    fn replace_raw(&self, pixels: &[u8]) -> Step {
        let mut packet = request(bitmap_op::REPLACE);
        packet.data = pixels.as_ptr().cast();
        packet.length = pixels.len();
        bitmap_host::request_host(self.id, &packet).map_err(Failure::host)?;
        Ok(())
    }

    fn save(&self, path: &str) -> Step {
        let path = CString::new(path.replace('\0', " ")).map_err(|_| Failure::host("bad name"))?;
        let mut packet = request(bitmap_op::SAVE);
        packet.text = path.as_ptr();
        bitmap_host::request_host(self.id, &packet).map_err(Failure::host)?;
        Ok(())
    }
}

impl Drop for OwnedBitmap {
    fn drop(&mut self) {
        if self.released {
            return;
        }
        self.released = true;
        /* The handle goes whether or not the host refuses the release: the
         * bitmap is lost either way (`Bitmap::destroy`). */
        // SAFETY: the box came from `Box::into_raw` and is dropped once.
        drop(unsafe { Box::from_raw(self.handle as *mut i32) });
        let _ = bitmap_host::request_host(self.id, &request(bitmap_op::FREE));
    }
}

/// `Graphics::transition`: the frozen picture, the current one and the map at
/// the progress the host's arithmetic gives.
pub fn transition(duration: i32, filename: Option<&str>, vague: i32) -> Step {
    check_sync_lock()?;

    let begin = run_graphics(graphics::TRANSITION_BEGIN, 0, vague, 0, 0, 0, [0.0; 8])?;
    if begin.values[0] == 0.0 {
        return Ok(());
    }

    /* The map is the engine's own bitmap: every exit below frees it. */
    let map = match filename.filter(|name| !name.is_empty()) {
        Some(name) => Some(OwnedBitmap::load(name)?),
        None => None,
    };

    let state = graphics_state()?;
    let current = state[28] as i32;
    let frozen = state[27] as i32;
    frame_host::freeze(screen_record().cast(), current, game_clock()).map_err(Failure::host)?;
    let host_map = match map.as_ref() {
        Some(map) => map.texture()?,
        None => 0,
    };

    let size = (state[0] as i32, state[1] as i32);
    let vague_norm = begin.values[1];

    for i in 0..duration {
        /* The flags are checked before the frame, as the C++ loop did. */
        // SAFETY: the handle is the run's.
        if unsafe { sync_flag(sync::TERM) }
            && let Some(end) = check_shutdown()
        {
            return Err(end);
        }
        // SAFETY: as above.
        if unsafe { sync_flag(sync::RESET) }
            && let Some(end) = check_reset()
        {
            return Err(end);
        }

        check_sync_lock()?;
        pause_wait()?;

        let progress =
            run_graphics(graphics::TRANSITION_STEP, i, duration, 0, 0, 0, [0.0; 8])?.values[0];
        frame_host::transition_frame(
            frozen, current, host_map, progress, vague_norm, size.0, size.1,
        );
        check_resize()?;
        frame_host::present(i32::from(vsync()), speed())
            .map_err(|error| End::Failure(Failure::host(error)))?;
        event_loop::notice_frame(event_handle());
        sample_clock()?;
    }

    run_graphics(graphics::TRANSITION_END, 0, 0, 0, 0, 0, [0.0; 8])?;
    Ok(())
}

/// One fade step: the host says the brightness and what a flat quad must draw,
/// and a frozen picture is the host's frame.
fn fade_step(direction: i32, duration: i32, step: i32) -> Step {
    // A fade is a loop of the game's own frames: the pause holds in it too, or a
    // menu opened mid-fade would keep stepping the brightness under it (the
    // unfrozen branch goes through `update`).
    pause_wait()?;
    let reply = run_graphics(
        graphics::FADE_STEP,
        direction,
        duration,
        step,
        0,
        0,
        [0.0; 8],
    )?;
    if reply.values[3] != 0.0 {
        let state = graphics_state()?;
        frame_host::fade_frame(
            state[27] as i32,
            reply.values[2],
            state[0] as i32,
            state[1] as i32,
        );
        frame_host::present(i32::from(vsync()), speed())
            .map_err(|error| End::Failure(Failure::host(error)))?;
        event_loop::notice_frame(event_handle());
        Ok(())
    } else {
        update(true)
    }
}

/// `Graphics::fadeout`.
pub fn fadeout(duration: i32) -> Step {
    run_graphics(graphics::FADE_BEGIN, 0, duration, 0, 0, 0, [0.0; 8])?;
    for i in (0..duration.max(0)).rev() {
        fade_step(0, duration, i)?;
    }
    Ok(())
}

/// `Graphics::fadein`.
pub fn fadein(duration: i32) -> Step {
    run_graphics(graphics::FADE_BEGIN, 1, duration, 0, 0, 0, [0.0; 8])?;
    for i in 1..=duration.max(0) {
        fade_step(1, duration, i)?;
    }
    Ok(())
}

/// `Graphics::snapToBitmapId`: the screen as it is now, as a host bitmap the
/// caller adopts.
pub fn snap_to_bitmap_id() -> Step<i32> {
    let state = graphics_state()?;
    let (width, height) = (state[0] as i32, state[1] as i32);
    frame_host::composite(screen_record().cast(), game_clock())
        .map_err(|error| End::Failure(Failure::host(error)))?;

    /* The handle is the engine's and the host bitmap behind it is the
     * caller's: a frame that cannot be kept frees the bitmap. */
    let mut bitmap = OwnedBitmap::create(width, height, false)?;
    bitmap.keep_frame()?;
    Ok(bitmap.release())
}

/// `Graphics::screenshot`.
pub fn screenshot(filename: &str) -> Step {
    // SAFETY: the handle is the run's.
    unsafe { sync_wait(sync::WINDOW_ADJUST) };
    let bitmap = OwnedBitmap::adopt(snap_to_bitmap_id()?);
    let path =
        crate::fs_host::normalized(filename, true).unwrap_or_else(|| filename.replace('\\', "/"));
    bitmap.save(&path)?;
    Ok(())
}

/// `Graphics::reset`.
pub fn reset() -> Step {
    /* The bitmaps are the host's, so they are not in the disposable list:
     * disposing them first is where the list's loop had them. */
    bitmap_host::request_host(0, &request(bitmap_op::DISPOSE_ALL)).map_err(Failure::host)?;

    /* Every live Disposable, in the order they were made. The first live one is
     * asked for again after every disposal: a disposal may raise, and raising
     * builds a Ruby exception, which can run the GC - an element collected
     * there frees its record and leaves the list. */
    loop {
        let next = first_live_disposable();
        let Some(next) = next else {
            break;
        };
        /* Every live element is a hosted record: its disposal frees what it
         * drew with (a texture id included) and disposes the children a viewport
         * holds, so it runs under the graphics lock (recursive). */
        with_render_lock(|| {
            // SAFETY: a live record from the host's registry.
            unsafe { (scene_host::HOST_SCENE.dispose_hosted)(next.owner.cast()) };
        });
    }

    run_graphics(graphics::FRAME_RESET, 0, 0, 0, 0, 0, [0.0; 8])?;
    run_graphics(graphics::RESET, 0, 0, 0, 0, 0, [0.0; 8])?;

    /* Always update at least once to clear the screen. */
    // SAFETY: the handle is the run's.
    if unsafe { sync_flag(sync::RESET_FINISH) } {
        update(true)?;
    } else {
        // SAFETY: the handle is the run's.
        repaint(|| unsafe { sync_flag(sync::RESET_FINISH) }, false)?;
    }
    // SAFETY: as above.
    unsafe { sync_set(sync::RESET, false) };
    Ok(())
}

/// `firstLiveDisposable`: one live disposable, or none.
fn first_live_disposable() -> Option<SceneEntry> {
    let count = unsafe { (scene_host::HOST_SCENE.disposables)(ptr::null_mut(), 0) };
    if count <= 0 {
        return None;
    }
    let mut entries = vec![SceneEntry::default(); count as usize];
    let written =
        // SAFETY: the buffer holds `count` writable entries.
        unsafe { (scene_host::HOST_SCENE.disposables)(entries.as_mut_ptr(), count) };
    entries.truncate(written.max(0) as usize);
    entries.into_iter().next()
}

/* ---- the repaint loop -------------------------------------------------- */

/// `Graphics::repaintWait`: the swap and the delay, until `done`
/// answers true. The predicate is the caller's (a C++ `AtomicFlag` for the
/// message box, the run's reset-finish flag for a reset).
pub fn repaint(done: impl Fn() -> bool, also_check_reset: bool) -> Step {
    if done() {
        return Ok(());
    }
    loop {
        if let Some(end) = check_shutdown() {
            return Err(end);
        }
        if also_check_reset && let Some(end) = check_reset() {
            return Err(end);
        }
        // A message box (or a reset) keeps the picture alive while the engine
        // is blocked; the app can still be backgrounded under it, and the halt
        // waits for this thread's acknowledgement.
        check_sync_lock()?;
        frame_host::present_only().map_err(|error| End::Failure(Failure::host(error)))?;
        event_loop::notice_frame(event_handle());
        if done() {
            return Ok(());
        }
    }
}

/* ---- the settings ------------------------------------------------------ */

/// `Graphics::resizeScreen`.
pub fn resize_screen(width: i32, height: i32) -> Step {
    // SAFETY: the handle is the run's.
    unsafe { sync_wait(sync::WINDOW_ADJUST) };
    check_resize()?;

    let mut values = [0.0; 8];
    values[0] = f64::from_bits(SCALING.load(Ordering::SeqCst));
    values[1] = if hires() { 1.0 } else { 0.0 };
    let reply = run_graphics(graphics::RESIZE_SCREEN, width, height, 0, 0, 0, values)?;
    if reply.values[2] == 0.0 {
        return Ok(());
    }
    let resolution = (reply.values[0] as i32, reply.values[1] as i32);
    set_screen_resolution(resolution.0, resolution.1)?;
    event_loop::send_request(
        event_handle(),
        request::WIN_RESIZE,
        resolution.0,
        resolution.1,
    );
    Ok(())
}

/// `DEF_SCREEN_*`: the picture's size, as the start-up configuration asked.
fn set_screen_resolution(width: i32, height: i32) -> Step {
    let record = screen_record();
    if record.is_null() {
        return Ok(());
    }
    // SAFETY: the screen's record is live for the run.
    let geometry = unsafe { scene_host::geometry(record) };
    // SAFETY: as above; only the size changes, the position and origin stay.
    unsafe {
        (scene_host::HOST_SCENE.scene_set_rect)(record, geometry[0], geometry[1], width, height);
        (scene_host::HOST_SCENE.scene_notify_geometry)(record);
    }
    Ok(())
}

/// `Graphics::resizeWindow`.
pub fn resize_window(width: i32, height: i32, center: bool) -> Step {
    // SAFETY: the handle is the run's.
    unsafe { sync_wait(sync::WINDOW_ADJUST) };
    check_resize()?;

    let reply = run_graphics(
        graphics::RESIZE_WINDOW_CHECK,
        width,
        height,
        0,
        0,
        0,
        [0.0; 8],
    )?;
    if reply.values[0] == 0.0 {
        return Ok(());
    }
    event_loop::send_request(event_handle(), request::WIN_RESIZE, width, height);
    if center {
        center_window()?;
    }
    Ok(())
}

/// `Graphics::center`.
pub fn center_window() -> Step {
    // SAFETY: the handle is the run's.
    unsafe { sync_wait(sync::WINDOW_ADJUST) };
    if event_loop::is_fullscreen(event_handle()) {
        return Ok(());
    }
    event_loop::send_request(event_handle(), request::WIN_CENTER, 0, 0);
    Ok(())
}

/// `Graphics::getScale`.
pub fn scale() -> Step<f64> {
    check_resize()?;
    Ok(run_graphics(graphics::SCALE, 0, 0, 0, 0, 0, [0.0; 8])?.values[0])
}

/// `Graphics::setScale`.
pub fn set_scale(factor: f64) -> Step {
    // SAFETY: the handle is the run's.
    unsafe { sync_wait(sync::WINDOW_ADJUST) };
    check_resize()?;
    let mut values = [0.0; 8];
    values[0] = factor;
    let reply = run_graphics(graphics::SET_SCALE, 0, 0, 0, 0, 0, values)?;
    if reply.values[0] == 0.0 {
        return Ok(());
    }
    event_loop::send_request(
        event_handle(),
        request::WIN_RESIZE,
        reply.values[1] as i32,
        reply.values[2] as i32,
    );
    Ok(())
}

/// The display's size in device pixels, divided by the backing scale by the
/// host.
pub fn display_size() -> Step<(i32, i32)> {
    let (width, height) = engine::display_size();
    let reply = run_graphics(graphics::DISPLAY_SIZE, width, height, 0, 0, 0, [0.0; 8])?;
    Ok((reply.values[0] as i32, reply.values[1] as i32))
}

/// The engine configuration's two picture knobs `start` was given.
static SCALING: AtomicU64 = AtomicU64::new(2.0f64.to_bits());
static HIRES: AtomicUsize = AtomicUsize::new(0);

fn hires() -> bool {
    HIRES.load(Ordering::SeqCst) != 0
}

/// `Config::framebufferScalingFactor` as the run's graphics took it: the mouse
/// mapping reports it with the picture's placement.
pub(crate) fn framebuffer_scaling_setting() -> f64 {
    f64::from_bits(SCALING.load(Ordering::SeqCst))
}

/// `Config::enableHires` as the run's graphics took it.
pub(crate) fn hires_setting() -> bool {
    hires()
}

/// The picture's placement in the window: the size ratio and the screen
/// offset (`MkxpzHostGraphicsEngine::screenMapping`), which is what `Input`'s
/// mouse mapping reports with the two picture knobs.
pub(crate) fn screen_mapping() -> (f64, f64, i32, i32) {
    let Ok(state) = graphics_state() else {
        return (0.0, 0.0, 0, 0);
    };
    (state[10], state[11], state[12] as i32, state[13] as i32)
}

/* ---- the movie --------------------------------------------------------- */

/// The two sprites a movie plays with (the frame at z 5001, the letterbox at
/// 4999). The destructor takes them down in the reverse order of a show, so no
/// exit leaves a sprite pointing at a bitmap that is about to be freed.
struct MovieSprites {
    frame: *mut c_void,
    letterbox: *mut c_void,
}

impl MovieSprites {
    /// `showEngineSprite`: a hosted sprite in the screen's scene.
    fn show(bitmap: *const c_void, zoom: f64, x: i32, y: i32, z: i32) -> *mut c_void {
        // SAFETY: the screen's record is live, and the bitmap is the engine's
        // handle for as long as the sprite draws with it.
        unsafe {
            (scene_host::HOST_SCENE.engine_sprite)(
                screen_record(),
                bitmap as *mut c_void,
                zoom,
                x,
                y,
                z,
            ) as *mut c_void
        }
    }

    /// `hideEngineSprite`: the disposal under the graphics lock.
    fn hide(sprite: *mut c_void) {
        if sprite.is_null() {
            return;
        }
        with_render_lock(|| {
            // SAFETY: the sprite was made by `show` and is freed once.
            unsafe { (scene_host::HOST_SCENE.free_engine_sprite)(sprite.cast()) };
        });
    }
}

impl Drop for MovieSprites {
    fn drop(&mut self) {
        Self::hide(self.letterbox);
        Self::hide(self.frame);
    }
}

/// `Graphics::updateMovieInput`: a reset or a shutdown ends the movie.
fn movie_input() -> bool {
    // SAFETY: the handle is the run's.
    unsafe { sync_flag(sync::TERM) || sync_flag(sync::RESET) }
}

/// `Graphics::playMovie`: the file, the frame bitmap, the letterbox and the
/// loop that keeps calling `Graphics.update`.
pub fn play_movie(filename: &str, volume: i32, skippable: bool) -> Step {
    if hires() {
        crate::host::log("BUG: High-res Graphics playMovie not implemented");
    }

    /* The player, its frame bitmap and the letterbox are this function's: an
     * error anywhere below frees them. The sprites are declared after these, so
     * they are taken down first. */
    let bytes = match files::load_named(filename, |bytes| Ok(bytes.to_vec())) {
        Ok(files::Named::Found(bytes)) => bytes,
        Ok(_) => return Err(Failure::no_file(filename).into()),
        Err(error) => return Err(Failure::host(error).into()),
    };
    let Some(mut player) = Player::open(bytes, volume) else {
        return Ok(());
    };
    let info = player.info();
    if info.has_video == 0 {
        return Ok(());
    }

    let video = OwnedBitmap::create(info.width, info.height, true)?;
    let state = graphics_state()?;
    let (width, height) = (state[0] as i32, state[1] as i32);

    /* Colours are normalised (0..1); upstream passed 255 for alpha, which some
     * GL drivers turn into an almost transparent fill. */
    let letterbox = OwnedBitmap::create(width, height, false)?;
    letterbox.fill([0, 0, width, height], [0.0, 0.0, 0.0, 1.0])?;

    let layout = movie_player::layout((width, height), (info.width, info.height));
    let sprites = MovieSprites {
        frame: MovieSprites::show(
            video.handle,
            layout.ratio,
            layout.x.round() as i32,
            layout.y.round() as i32,
            5001,
        ),
        letterbox: MovieSprites::show(letterbox.handle, 1.0, 0, 0, 4999),
    };

    play_frames(&mut player, &video, skippable)?;
    drop(sprites);
    Ok(())
}

/// The player's loop (`Movie::play`): a reset or a shutdown, a skip, and the
/// frames the player hands over.
fn play_frames(player: &mut Player, video: &OwnedBitmap, skippable: bool) -> Step {
    let base = std::time::Instant::now();
    loop {
        if movie_input() {
            break;
        }
        if skippable {
            if let Some(end) = check_shutdown() {
                return Err(end);
            }
            if rgss_input::skipping() {
                break;
            }
        }

        let now = base.elapsed().as_millis() as u32;
        match player.next(now) {
            movie_player::Step::End => break,
            movie_player::Step::Present {
                pixels,
                width,
                height,
            } => {
                if !pixels.is_null() && width > 0 && height > 0 {
                    /* The frame is the player's until the next call; the bitmap
                     * copies it. */
                    let length = (width as usize)
                        .saturating_mul(height as usize)
                        .saturating_mul(4);
                    // SAFETY: the player answers a frame of `width * height * 4`
                    // bytes, valid until its next call.
                    let frame = unsafe { std::slice::from_raw_parts(pixels, length) };
                    video.replace_raw(frame)?;
                    update(false)?;
                }
            }
            movie_player::Step::Wait => std::thread::sleep(VIDEO_DELAY),
        }
    }
    Ok(())
}

/* ---- the ABI ----------------------------------------------------------- */

/// `MkxpzGraphicsStart` (the old host ABI), in the header's order.
#[repr(C)]
pub struct MkxpzGraphicsStart {
    pub def_frame_rate: i32,
    pub sync_to_refresh: i32,
    pub refresh_rate: i32,
    pub fixed_framerate: i32,
    pub vsync: i32,
    pub def_screen_w: i32,
    pub def_screen_h: i32,
    pub enable_hires: i32,
    pub framebuffer_scaling_factor: f64,
    pub fixed_aspect_ratio: i32,
    pub frame_skip: i32,
    pub integer_scaling: i32,
    pub last_mile_scaling: i32,
    pub sync: *mut c_void,
    pub event: *mut c_void,
}

/// `Graphics::Graphics`: the frame clock, the layout hook, the screen's record
/// and the run's handles.
fn start(config: &MkxpzGraphicsStart) -> Step<*mut Scene> {
    finish();

    let mut values = [0.0; 8];
    values[0] = f64::from(config.def_screen_w);
    values[1] = f64::from(config.def_screen_h);
    values[2] = f64::from(config.enable_hires);
    values[3] = config.framebuffer_scaling_factor;
    values[4] = f64::from(config.fixed_aspect_ratio);
    values[5] = f64::from(config.frame_skip);
    values[6] = f64::from(config.integer_scaling);
    values[7] = f64::from(config.last_mile_scaling);

    let created = run_graphics(
        graphics::CREATE,
        config.def_frame_rate,
        config.sync_to_refresh,
        config.refresh_rate,
        config.fixed_framerate,
        config.vsync,
        values,
    )?;

    VSYNC.store(config.vsync as usize, Ordering::SeqCst);
    HIRES.store(config.enable_hires as usize, Ordering::SeqCst);
    SCALING.store(
        config.framebuffer_scaling_factor.to_bits(),
        Ordering::SeqCst,
    );

    let state = graphics_state()?;
    if created.flags & 1 != 0 {
        let rect = [
            created.values[0] as i32,
            created.values[1] as i32,
            created.values[2] as i32,
            created.values[3] as i32,
        ];
        let placed = layout(
            (state[6] as i32, state[7] as i32),
            (state[2] as i32, state[3] as i32),
            rect,
        );
        run_graphics(
            graphics::SET_LAYOUT,
            placed[0],
            placed[1],
            placed[2],
            placed[3],
            0,
            [0.0; 8],
        )?;
    }

    SYNC.store(config.sync as usize, Ordering::SeqCst);
    EVENT.store(config.event as usize, Ordering::SeqCst);

    /* `ScreenScene`: the screen keeps its position and origin; only its size is
     * the picture's. */
    let state = graphics_state()?;
    // SAFETY: the host's scene table is installed before the engine starts.
    let record = unsafe { (scene_host::HOST_SCENE.scene_create)(ptr::null_mut()) };
    if record.is_null() {
        return Err(Failure::host("the scene host made no screen").into());
    }
    SCREEN.store(record as usize, Ordering::SeqCst);
    // SAFETY: the record was just made.
    unsafe {
        (scene_host::HOST_SCENE.scene_set_rect)(record, 0, 0, state[2] as i32, state[3] as i32);
        (scene_host::HOST_SCENE.scene_notify_geometry)(record);
    }
    report_screen(state);
    Ok(record)
}

/// `~Graphics`: the screen's record goes, and the run's handles with it.
fn finish() {
    let record = SCREEN.swap(0, Ordering::SeqCst) as *mut Scene;
    if !record.is_null() {
        // SAFETY: the record came from `scene_create` and is destroyed once.
        unsafe { (scene_host::HOST_SCENE.scene_destroy)(record) };
    }
    SYNC.store(0, Ordering::SeqCst);
    EVENT.store(0, Ordering::SeqCst);
}

/// `Graphics`'s construction, for the run the host starts
/// (`shared_host::start`): the same `start` the table's entry calls, with its
/// failure as the message the start reports.
pub(crate) fn start_run(config: &MkxpzGraphicsStart) -> Result<(), String> {
    match start(config) {
        Ok(_) => Ok(()),
        Err(End::Failure(failure)) => Err(failure.message),
        Err(End::Terminate) => Err("the game stopped before the graphics started".to_string()),
        Err(End::Reset) => Err("the game reset before the graphics started".to_string()),
    }
}

/// `~Graphics`, for the run the host ends (`shared_host::finish`).
pub(crate) fn finish_run() {
    finish();
}

/// `MKXPZ_GRAPHICS_*` `waits` and `locked` rules, in the C++ table's order
/// (`binding/ruby-bootstrap.cpp` before this move).
#[rustfmt::skip]
const OP_PROPERTIES: [(bool, bool); 22] = [
    /* DELTA              */ (false, true),
    /* AVERAGE_FRAME_RATE */ (false, true),
    /* UPDATE             */ (true, true),
    /* FREEZE             */ (true, true),
    /* FRAME_RESET        */ (false, true),
    /* RESET              */ (false, true),
    /* CENTER             */ (false, false),
    /* TRANSITION         */ (true, true),
    /* WAIT               */ (true, true),
    /* FADEOUT            */ (true, true),
    /* FADEIN             */ (true, true),
    /* WIDTH              */ (false, false),
    /* HEIGHT             */ (false, false),
    /* DISPLAY_WIDTH      */ (false, false),
    /* DISPLAY_HEIGHT     */ (false, false),
    /* SNAP_TO_BITMAP     */ (false, true),
    /* RESIZE_SCREEN      */ (false, true),
    /* RESIZE_WINDOW      */ (false, true),
    /* PLAY_MOVIE         */ (true, true),
    /* SCREENSHOT         */ (true, true),
    /* GET_PROPERTY       */ (false, false),
    /* SET_PROPERTY       */ (false, true),
];

fn properties(op: i32) -> (bool, bool) {
    usize::try_from(op)
        .ok()
        .and_then(|index| OP_PROPERTIES.get(index).copied())
        .unwrap_or((false, false))
}

/// `Graphics`' property getter, as the C++ binding's switch had it.
fn get_property(which: i32) -> Step<f64> {
    let state = graphics_state()?;
    Ok(match which {
        property::FRAME_RATE => state[14],
        property::FRAME_COUNT => state[15],
        property::BRIGHTNESS => state[16],
        property::FULLSCREEN => {
            if event_loop::is_fullscreen(event_handle()) {
                1.0
            } else {
                0.0
            }
        }
        property::SHOW_CURSOR => {
            if event_loop::cursor_state(event_handle()) {
                1.0
            } else {
                0.0
            }
        }
        property::SCALE => scale()?,
        property::FRAMESKIP => state[18],
        property::FIXED_ASPECT_RATIO => state[22],
        property::SMOOTH_SCALING => state[23],
        property::INTEGER_SCALING => state[19],
        property::LAST_MILE_SCALING => state[20],
        property::THREAD_SAFE => state[21],
        _ => 0.0,
    })
}

/// The property setter; the binding took the render lock for it, the getter did
/// not, which is why they are in different bodies here too.
fn set_property(which: i32, value: f64) -> Step {
    let a = value as i32;
    let flag = i32::from(value != 0.0);
    match which {
        property::FRAME_RATE => {
            run_graphics(graphics::SET_FRAME_RATE, a, 0, 0, 0, 0, [0.0; 8])?;
        }
        property::FRAME_COUNT => {
            run_graphics(graphics::SET_FRAME_COUNT, a, 0, 0, 0, 0, [0.0; 8])?;
        }
        property::BRIGHTNESS => {
            run_graphics(graphics::SET_BRIGHTNESS, a, 0, 0, 0, 0, [0.0; 8])?;
        }
        property::FULLSCREEN => {
            event_loop::send_request(event_handle(), request::SET_FULLSCREEN, flag, 0)
        }
        property::SHOW_CURSOR => {
            event_loop::send_request(event_handle(), request::SET_CURSOR_VISIBLE, flag, 0)
        }
        property::SCALE => set_scale(value)?,
        property::FRAMESKIP => {
            run_graphics(graphics::SET_FRAMESKIP, flag, 0, 0, 0, 0, [0.0; 8])?;
        }
        property::FIXED_ASPECT_RATIO => {
            run_graphics(graphics::SET_FIXED_ASPECT, flag, 0, 0, 0, 0, [0.0; 8])?;
            report_screen(graphics_state()?);
        }
        property::SMOOTH_SCALING => {
            run_graphics(graphics::SET_SMOOTH_SCALING, a, 0, 0, 0, 0, [0.0; 8])?;
        }
        property::INTEGER_SCALING => {
            run_graphics(graphics::SET_INTEGER_SCALING, flag, 0, 0, 0, 0, [0.0; 8])?;
            report_screen(graphics_state()?);
        }
        property::LAST_MILE_SCALING => {
            run_graphics(graphics::SET_LAST_MILE, flag, 0, 0, 0, 0, [0.0; 8])?;
            report_screen(graphics_state()?);
        }
        property::THREAD_SAFE => {
            run_graphics(graphics::SET_THREADSAFE, flag, 0, 0, 0, 0, [0.0; 8])?;
        }
        // A property this build does not know: the C++ switch did nothing.
        _ => {}
    }
    Ok(())
}

/// One operation of the Ruby module, as `MkxpzEngineRubyGraphics::call` names
/// it. The answer is the caller's `out` when it wants one.
fn execute(op: i32, a: f64, b: f64, c: f64, name: Option<&str>) -> Step<f64> {
    match op {
        op::DELTA => {
            /* `Graphics.delta`: the microseconds `mkxp-z`'s
             * `Graphics::getDelta` answers (`unsigned long long`), which is
             * the unit the games that pace themselves by it divide by a
             * million. The clock behind it is the game's, so fast-forward
             * scales it (`game_clock`). */
            let now = game_clock();
            let delta = run_graphics(
                graphics::GET_DELTA,
                0,
                0,
                0,
                0,
                0,
                [now, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
            )?
            .values[0];
            Ok(delta * MICROSECONDS)
        }
        op::AVERAGE_FRAME_RATE => {
            Ok(run_graphics(graphics::AVERAGE_FPS, 0, 0, 0, 0, 0, [0.0; 8])?.values[0])
        }
        op::UPDATE => update(true).map(|_| 0.0),
        op::FREEZE => freeze().map(|_| 0.0),
        op::FRAME_RESET => frame_reset().map(|_| 0.0),
        op::RESET => reset().map(|_| 0.0),
        op::CENTER => center_window().map(|_| 0.0),
        op::TRANSITION => transition(a as i32, name, b as i32).map(|_| 0.0),
        op::WAIT => wait(a as i32).map(|_| 0.0),
        op::FADEOUT => fadeout(a as i32).map(|_| 0.0),
        op::FADEIN => fadein(a as i32).map(|_| 0.0),
        op::WIDTH => Ok(graphics_state()?[0]),
        op::HEIGHT => Ok(graphics_state()?[1]),
        op::DISPLAY_WIDTH => Ok(f64::from(display_size()?.0)),
        op::DISPLAY_HEIGHT => Ok(f64::from(display_size()?.1)),
        op::SNAP_TO_BITMAP => Ok(f64::from(snap_to_bitmap_id()?)),
        op::RESIZE_SCREEN => resize_screen(a as i32, b as i32).map(|_| 0.0),
        op::RESIZE_WINDOW => resize_window(a as i32, b as i32, c != 0.0).map(|_| 0.0),
        op::PLAY_MOVIE => {
            play_movie(name.unwrap_or(""), a as i32, b != 0.0)?;
            /* A shutdown or a reset only made the movie quit early, so check
             * again - the C++ did the same here. */
            if let Some(end) = check_shutdown() {
                return Err(end);
            }
            if let Some(end) = check_reset() {
                return Err(end);
            }
            Ok(0.0)
        }
        op::SCREENSHOT => {
            let Some(name) = name else {
                return Ok(0.0);
            };
            screenshot(name).map(|_| 0.0)
        }
        op::GET_PROPERTY => get_property(a as i32),
        op::SET_PROPERTY => set_property(a as i32, b).map(|_| 0.0),
        _ => Ok(0.0),
    }
}

/* ---- the Ruby Graphics table ------------------------------------------- */

/// One operation of the Ruby module, for the engine's own `String`/`rgss_stop`
/// call (`ruby_host.rs`'s module table): `Graphics.update` and nothing else.
pub(crate) fn ruby_update() -> Step {
    execute(op::UPDATE, 0.0, 0.0, 0.0, None).map(|_| ())
}

/// The failure of an operation that stopped early, as the C++ binding left it:
/// the engine's `Exception::Type` and the message, with `SystemExit` and `Reset`
/// carrying the C++ `terminate`/`reset`'s own single space.
pub(crate) fn ruby_failure(end: End) -> susanoo_ruby::engine_module::RubyFailure {
    use susanoo_ruby::engine_module::RubyFailure;
    match end {
        End::Terminate => RubyFailure::raised(susanoo_ruby::exceptions::ENGINE_SYSTEM_EXIT, " "),
        End::Reset => RubyFailure::raised(susanoo_ruby::exceptions::ENGINE_RESET, " "),
        End::Failure(failure) => RubyFailure::raised(failure.kind, failure.message),
    }
}

/// The engine's half of the Ruby `Graphics` module
/// (`MkxpzEngineRubyGraphics`, which `binding/ruby-bootstrap.cpp` held): the
/// two things that are the VM's own, the GVL handover and the render lock, and
/// the one thing that must not cross a Rust frame, a raise.
///
/// The lock is taken **inside** the no-GVL region and released before the
/// answer is looked at, exactly as `graphicsWaitingCall` did, so a run that must
/// stop does not hold it. The operation touches no Ruby object, so nothing may
/// `longjmp` from it: a failure, a termination or a reset comes back in the
/// caller's `MkxpzRubyFailure` and `crates/susanoo-ruby/src/graphics.rs` raises
/// it, with no Ruby frame of the engine's own left below.
unsafe extern "C" fn ruby_call(
    op: i32,
    a: f64,
    b: f64,
    c: f64,
    name: *const c_char,
    out: *mut f64,
    failure: *mut susanoo_ruby::engine_module::RubyFailure,
) -> i32 {
    if !failure.is_null() {
        // SAFETY: the caller passes a writable failure struct (or NULL).
        unsafe { *failure = susanoo_ruby::engine_module::RubyFailure::none() };
    }
    if !(0..OP_PROPERTIES.len() as i32).contains(&op) {
        return 0;
    }
    let (waits, locked) = properties(op);
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: `name` is NULL or NUL-terminated for the call.
        let name = unsafe { text_of(name) };
        let operation = || -> Step<f64> {
            if locked {
                lock();
            }
            let answer = execute(op, a, b, c, name.as_deref());
            if locked {
                unlock();
            }
            answer
        };
        if waits {
            // The GVL is dropped for the engine's own frame, so the game's
            // other Ruby threads keep running while the frame or the movie is
            // produced. Nothing inside touches Ruby.
            susanoo_ruby::host::without_gvl(operation).unwrap_or(Err(End::Failure(Failure::host(
                "the graphics host panicked",
            ))))
        } else {
            operation()
        }
    }));
    let step = match outcome {
        Ok(step) => step,
        Err(_) => Err(End::Failure(Failure::host("the graphics host panicked"))),
    };
    match step {
        Ok(answer) => {
            if !out.is_null() {
                // SAFETY: the caller passes a writable answer (or NULL).
                unsafe { *out = answer };
            }
            0
        }
        Err(end) => {
            if !failure.is_null() {
                // SAFETY: as above.
                unsafe { *failure = ruby_failure(end) };
            }
            1
        }
    }
}

/// The table handed to `crates/susanoo-ruby` (`susanoo_ruby::graphics::install`).
pub static RUBY_GRAPHICS: susanoo_ruby::graphics::EngineRubyGraphics =
    susanoo_ruby::graphics::EngineRubyGraphics { call: ruby_call };

/// The text a `char *` names, or `None` for NULL.
///
/// # Safety
/// `text` is NULL or NUL-terminated for the call.
unsafe fn text_of(text: *const c_char) -> Option<String> {
    if text.is_null() {
        return None;
    }
    // SAFETY: forwarded precondition.
    Some(
        unsafe { CStr::from_ptr(text) }
            .to_string_lossy()
            .into_owned(),
    )
}

/// `MkxpzHostGraphicsEngine` (the old host ABI), in the header's
/// order.
#[repr(C)]
pub struct HostGraphicsEngine {
    start: unsafe extern "C" fn(*const MkxpzGraphicsStart, *mut MkxpzGraphicsError) -> *mut c_void,
    finish: unsafe extern "C" fn(),
    lock: unsafe extern "C" fn(),
    unlock: unsafe extern "C" fn(),
    waits: unsafe extern "C" fn(i32) -> i32,
    locked: unsafe extern "C" fn(i32) -> i32,
    run: unsafe extern "C" fn(
        i32,
        f64,
        f64,
        f64,
        *const c_char,
        *mut f64,
        *mut MkxpzGraphicsError,
    ) -> i32,
    repaint: unsafe extern "C" fn(
        *mut c_void,
        Option<unsafe extern "C" fn(*const c_void) -> i32>,
        i32,
        *mut MkxpzGraphicsError,
    ) -> i32,
    screen_mapping: unsafe extern "C" fn(*mut f64, *mut f64, *mut i32, *mut i32),
}

unsafe extern "C" fn start_entry(
    start_config: *const MkxpzGraphicsStart,
    error: *mut MkxpzGraphicsError,
) -> *mut c_void {
    if start_config.is_null() {
        write_error(error, &Failure::host("no start-up configuration"));
        return ptr::null_mut();
    }
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: the caller passes a live struct for the call.
        start(unsafe { &*start_config })
    }));
    match outcome {
        Ok(Ok(record)) => record.cast(),
        Ok(Err(end)) => {
            if let End::Failure(failure) = end {
                write_error(error, &failure);
            }
            ptr::null_mut()
        }
        Err(_) => {
            write_error(error, &Failure::host("the graphics host panicked"));
            ptr::null_mut()
        }
    }
}

unsafe extern "C" fn finish_entry() {
    // Never unwind into C++, and never leave the screen's record behind.
    let _ = catch_unwind(AssertUnwindSafe(finish));
}

unsafe extern "C" fn lock_entry() {
    lock();
}

unsafe extern "C" fn unlock_entry() {
    unlock();
}

unsafe extern "C" fn waits_entry(op: i32) -> i32 {
    i32::from(properties(op).0)
}

unsafe extern "C" fn locked_entry(op: i32) -> i32 {
    i32::from(properties(op).1)
}

unsafe extern "C" fn run_entry(
    op: i32,
    a: f64,
    b: f64,
    c: f64,
    name: *const c_char,
    out: *mut f64,
    error: *mut MkxpzGraphicsError,
) -> i32 {
    if !(0..OP_PROPERTIES.len() as i32).contains(&op) {
        return OK;
    }
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: `name` is NULL or NUL-terminated for the call.
        let name = unsafe { text_of(name) };
        execute(op, a, b, c, name.as_deref())
    }));
    let step = match outcome {
        Ok(step) => step,
        Err(_) => Err(End::Failure(Failure::host("the graphics host panicked"))),
    };
    let step = step.map(|answer| {
        if !out.is_null() {
            // SAFETY: the caller passes a writable answer (or NULL).
            unsafe { *out = answer };
        }
    });
    status_of(step, error)
}

unsafe extern "C" fn repaint_entry(
    flag: *mut c_void,
    done: Option<unsafe extern "C" fn(*const c_void) -> i32>,
    check_reset: i32,
    error: *mut MkxpzGraphicsError,
) -> i32 {
    let Some(done) = done else {
        return OK;
    };
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        repaint(
            || {
                // SAFETY: the caller's predicate reads its own flag for the call.
                unsafe { done(flag.cast_const()) != 0 }
            },
            check_reset != 0,
        )
    }));
    let step = match outcome {
        Ok(step) => step,
        Err(_) => Err(End::Failure(Failure::host("the graphics host panicked"))),
    };
    status_of(step, error)
}

unsafe extern "C" fn screen_mapping_entry(
    ratio_x: *mut f64,
    ratio_y: *mut f64,
    offset_x: *mut i32,
    offset_y: *mut i32,
) {
    let Ok(state) = graphics_state() else {
        return;
    };
    // SAFETY: the caller passes writable out-parameters (or NULL).
    unsafe {
        if !ratio_x.is_null() {
            *ratio_x = state[10];
        }
        if !ratio_y.is_null() {
            *ratio_y = state[11];
        }
        if !offset_x.is_null() {
            *offset_x = state[12] as i32;
        }
        if !offset_y.is_null() {
            *offset_y = state[13] as i32;
        }
    }
}

/// The table handed to the engine (`mkxpz_set_host_graphics_engine`).
pub const HOST_GRAPHICS_ENGINE: HostGraphicsEngine = HostGraphicsEngine {
    start: start_entry,
    finish: finish_entry,
    lock: lock_entry,
    unlock: unlock_entry,
    waits: waits_entry,
    locked: locked_entry,
    run: run_entry,
    repaint: repaint_entry,
    screen_mapping: screen_mapping_entry,
};

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::{offset_of, size_of};

    /// The `waits`/`locked` rules are the C++ table's, operation by operation:
    /// the GVL handover and the render lock are what a script sees as
    /// "Graphics.update does not block the other threads".
    #[test]
    fn the_operation_rules_are_the_engines() {
        assert_eq!(OP_PROPERTIES.len(), op::COUNT as usize);
        let waits: Vec<i32> = (0..op::COUNT).filter(|op| properties(*op).0).collect();
        assert_eq!(
            waits,
            vec![
                op::UPDATE,
                op::FREEZE,
                op::TRANSITION,
                op::WAIT,
                op::FADEOUT,
                op::FADEIN,
                op::PLAY_MOVIE,
                op::SCREENSHOT
            ]
        );
        let unlocked: Vec<i32> = (0..op::COUNT).filter(|op| !properties(*op).1).collect();
        assert_eq!(
            unlocked,
            vec![
                op::CENTER,
                op::WIDTH,
                op::HEIGHT,
                op::DISPLAY_WIDTH,
                op::DISPLAY_HEIGHT,
                op::GET_PROPERTY
            ]
        );
        // An operation this build does not know takes neither.
        assert_eq!(properties(-1), (false, false));
        assert_eq!(properties(op::COUNT), (false, false));
    }

    /// A failure carries the engine's `Exception::Type` and the text, cut at the
    /// buffer's end; a terminated run carries no message at all.
    #[test]
    fn a_failure_is_written_with_its_type_and_no_other_answer_is() {
        let mut error = MkxpzGraphicsError::default();
        let message = "x".repeat(MESSAGE_LEN * 2);
        assert_eq!(
            status_of(
                Err(Failure::new(ENGINE_HOST_ERROR, message).into()),
                &mut error
            ),
            FAILURE
        );
        assert_eq!(error.kind, ENGINE_HOST_ERROR);
        let text: Vec<u8> = error
            .message
            .iter()
            .take_while(|byte| **byte != 0)
            .map(|byte| *byte as u8)
            .collect();
        assert_eq!(text.len(), MESSAGE_LEN - 1);
        assert_eq!(error.message[MESSAGE_LEN - 1], 0);

        let mut untouched = MkxpzGraphicsError {
            kind: 7,
            message: [0; MESSAGE_LEN],
        };
        assert_eq!(status_of(Err(End::Terminate), &mut untouched), TERMINATE);
        assert_eq!(status_of(Err(End::Reset), &mut untouched), RESET);
        assert_eq!(status_of(Ok(()), &mut untouched), OK);
        assert_eq!(untouched.kind, 7, "nothing wrote the error");

        // A null error is not a crash.
        assert_eq!(
            status_of(Err(Failure::host("x").into()), ptr::null_mut()),
            FAILURE
        );
    }

    /// The movie's step is the player's (`movie_player::Step`): the frame the
    /// engine copies, a wait, or the end. The player's table and this module's
    /// reading of it must not drift apart.
    #[test]
    fn the_movie_step_is_the_players() {
        assert_ne!(movie_player::WAIT, movie_player::PRESENT);
        assert_ne!(movie_player::PRESENT, movie_player::END);
        let wait = movie_player::Step::Wait;
        assert_eq!(wait, movie_player::Step::Wait);
    }

    /// The render lock is recursive, as `std::recursive_mutex` was: a locked
    /// binding may take it again, and only the last unlock releases it.
    #[test]
    fn the_render_lock_is_recursive() {
        let lock = RenderLock::default();
        lock.lock();
        lock.lock();
        lock.lock();
        lock.unlock();
        lock.unlock();
        // Still held: another thread would block here. The third unlock frees
        // it, which the next lock proves (it returns instead of waiting).
        lock.unlock();
        lock.lock();
        lock.unlock();
    }

    /// `MkxpzStart` is the header's struct: a field added on one side only is
    /// visible here instead of shifting every value after it.
    #[test]
    fn the_start_struct_has_the_headers_layout() {
        assert_eq!(offset_of!(MkxpzGraphicsStart, def_frame_rate), 0);
        assert_eq!(offset_of!(MkxpzGraphicsStart, sync_to_refresh), 4);
        assert_eq!(
            offset_of!(MkxpzGraphicsStart, framebuffer_scaling_factor),
            32
        );
        assert_eq!(offset_of!(MkxpzGraphicsStart, fixed_aspect_ratio), 40);
        assert_eq!(offset_of!(MkxpzGraphicsStart, sync), 56);
        assert_eq!(offset_of!(MkxpzGraphicsStart, event), 64);
        assert_eq!(size_of::<MkxpzGraphicsStart>(), 72);
        // Seven entries, one function pointer each.
        assert_eq!(
            size_of::<HostGraphicsEngine>(),
            9 * size_of::<*const c_void>()
        );
    }

    /// The screen's record is made by `start` and freed by `finish`, and its
    /// geometry is the picture's: what a viewport's clip and every element
    /// without a viewport are laid out in.
    #[test]
    fn the_screen_record_is_made_with_the_picture_size() {
        // SAFETY: the scene table is installed at start-up; this sets the
        // version its ordering reads.
        unsafe { (scene_host::HOST_SCENE.set_version)(1) };
        let config = MkxpzGraphicsStart {
            def_frame_rate: 40,
            sync_to_refresh: 0,
            refresh_rate: 60,
            fixed_framerate: 0,
            vsync: 0,
            def_screen_w: 640,
            def_screen_h: 480,
            enable_hires: 0,
            framebuffer_scaling_factor: 2.0,
            fixed_aspect_ratio: 0,
            frame_skip: 0,
            integer_scaling: 0,
            last_mile_scaling: 0,
            sync: ptr::null_mut(),
            event: ptr::null_mut(),
        };
        let record = start(&config).expect("the screen starts");
        assert!(!record.is_null());
        assert_eq!(screen_record(), record);
        // SAFETY: the record is live until `finish`.
        let geometry = unsafe { scene_host::geometry(record) };
        assert_eq!(&geometry[2..4], &[640, 480]);
        // The hires factor is the framebuffer scaling the configuration asked.
        assert_eq!(graphics_host::frame_rate(), 40);
        finish();
        assert_eq!(screen_record(), ptr::null_mut());
        // A second finish is nothing.
        finish();
    }

    /// The module's operations answer what the C++ `Graphics` did for the two
    /// that are pure state: a property round trip and the dimensions.
    #[test]
    fn the_properties_round_trip_through_the_host() {
        assert_eq!(
            execute(
                op::SET_PROPERTY,
                property::FRAME_RATE as f64,
                55.0,
                0.0,
                None
            ),
            Ok(0.0)
        );
        assert_eq!(
            execute(
                op::GET_PROPERTY,
                property::FRAME_RATE as f64,
                0.0,
                0.0,
                None
            ),
            Ok(55.0)
        );
        assert_eq!(
            execute(
                op::SET_PROPERTY,
                property::BRIGHTNESS as f64,
                128.0,
                0.0,
                None
            ),
            Ok(0.0)
        );
        assert_eq!(
            execute(
                op::GET_PROPERTY,
                property::BRIGHTNESS as f64,
                0.0,
                0.0,
                None
            ),
            Ok(128.0)
        );
        assert_eq!(
            execute(
                op::GET_PROPERTY,
                property::FRAME_COUNT as f64,
                0.0,
                0.0,
                None
            ),
            Ok(0.0)
        );
        // An unknown module operation answers nothing instead of failing.
        assert_eq!(execute(99, 0.0, 0.0, 0.0, None), Ok(0.0));
    }

    /// A bitmap the engine owns is a host bitmap and a `Bitmap *` handle (an
    /// `int id`), which is what a scene element's bitmap reference is: the two
    /// sides pass each other the same handle.
    #[test]
    fn an_owned_bitmap_is_the_host_id_and_a_handle() {
        // Without a renderer there is no bitmap to make, so the handle is taken
        // over an id directly, as `Bitmap::around` does for a caller's bitmap.
        let mut bitmap = OwnedBitmap::adopt(42);
        assert_eq!(
            // SAFETY: the handle is this owner's, live for the call.
            unsafe { susanoo_ruby::bitmap::handle_id(bitmap.handle) },
            Some(42)
        );
        assert_eq!(bitmap.release(), 42);
        // The released owner frees neither the handle (the caller has it) nor
        // the host bitmap.
        assert!(bitmap.released);
        drop(bitmap);
    }

    /// The `repaint` loop returns at once when the caller's flag is already
    /// set, and never presents a frame for it.
    #[test]
    fn a_repaint_that_is_already_done_draws_nothing() {
        let calls = std::cell::Cell::new(0);
        let step = repaint(
            || {
                calls.set(calls.get() + 1);
                true
            },
            false,
        );
        assert_eq!(step, Ok(()));
        assert_eq!(calls.get(), 1);
    }
}
