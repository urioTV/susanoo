//! The engine's event loop, ported from `runtime/mkxp-z/src/eventthread.cpp`.
//!
//! The platform's events are `window.rs`'s queue; this module is the thread
//! that reads it. It is the engine's own thread (`mkxpz_main`'s
//! caller, `main.cpp`'s start-up plan), so:
//!
//! * it pulls the host's window events through [`window::wait_event`] and
//!   dispatches them — the frame's keys, the pointer and its cursor, touches,
//!   focus, the app's background/foreground transitions, a close;
//! * it keeps the engine's own queue, where the RGSS thread's requests (a
//!   fullscreen switch, a window resize, a rename, a message box, a text field,
//!   the frame counter) wait, and wakes the loop when one arrives;
//! * it keeps the loop's state: fullscreen, the cursor, the text a game's text
//!   field collected, the frame counter's flag, the pending title.
//!
//! What it does not own is the engine: `RGSSThreadData`'s configuration and its
//! window title stay C++'s, reached through the two calls of [`EngineData`] (see
//! the old host ABI). Those calls must not throw — a C++ exception may
//! never unwind through a Rust frame — so they are field accesses only. The
//! run's synchronisation state — the `SyncPoint`'s halt and resume, the flags
//! and the two coalesced window-size messages — is the host's too
//! (`sync_host.rs`), and the loop reaches it through the handle the caller passes
//! in [`EngineData::sync`]; it is not a table call because it is the same crate.
//! The one thing that used to be C++ here and could throw, the message box's
//! repaint wait, stays in C++ in `EventThread::showMessageBox`.

use std::collections::VecDeque;
use std::ffi::{CStr, c_char, c_int, c_void};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::sync_host::{self, EngineSync};
use crate::window::{self, MOD_LALT, MOD_LSHIFT, MOD_RALT, MOD_RSHIFT, MkxpzEvent};
use crate::{devices, graphics_host};

/// The key numbers the loop itself looks at: USB HID usage ids, the table the
/// host uses (`window::scancode_of`).
const KEY_RETURN: i32 = 40;
const KEY_F1: i32 = 58;
const KEY_F2: i32 = 59;
const KEY_F12: i32 = 69;

/// A finger's state, as `EventThread::TouchState` kept it: four fingers, in the
/// drawable's pixels. The host's on-screen pad reads the same touches from
/// `MkxpzEvent`s before the loop sees them; this is the engine's own copy of
/// them, as it was.
const MAX_FINGERS: usize = 4;

/// The text field's buffer stops growing here (as `textInputBuffer` did).
const TEXT_LIMIT: usize = 512;

/// `MkxpzEventRequest` from the old host ABI: the engine's own requests.
pub mod request {
    pub const SET_FULLSCREEN: i32 = 0;
    pub const WIN_RESIZE: i32 = 1;
    pub const WIN_REPOSITION: i32 = 2;
    pub const WIN_CENTER: i32 = 3;
    pub const WIN_RENAME: i32 = 4;
    pub const MESSAGE_BOX: i32 = 5;
    pub const SET_CURSOR_VISIBLE: i32 = 6;
    pub const TEXT_MODE: i32 = 7;
    pub const SETTINGS: i32 = 8;
    pub const QUIT: i32 = 9;
}

/// The loop's own messages (the `a` of a `MKXPZ_EVENT_ENGINE` it posted for
/// itself): the frame counter, and where the game's picture is.
const UPDATE_FPS: i32 = 10;
const UPDATE_SCREEN_RECT: i32 = 11;

/// `MkxpzEngineEventConfig` from the old host ABI: what the loop reads of
/// the configuration once, at start-up.
#[repr(C)]
#[derive(Default)]
pub struct EngineConfig {
    fullscreen: i32,
    any_alt_toggle_fs: i32,
    display_fps: i32,
    print_fps: i32,
    enable_reset: i32,
    enable_settings: i32,
    have_shared_state: i32,
    window_title: *const c_char,
}

/// `MkxpzEngineEventData` from the old host ABI: the engine state one
/// loop iteration needs, implemented by `eventthread.cpp` around a live
/// `RGSSThreadData`. Both entries return without throwing, and `sync` is the
/// handle of the run's synchronisation state, which this crate made
/// (`sync_host::create`) and the engine keeps for the run.
#[repr(C)]
pub struct EngineData {
    rt: *mut c_void,
    sync: *mut EngineSync,
    config: unsafe extern "C" fn(*mut c_void, *mut EngineConfig),
    set_title: unsafe extern "C" fn(*mut c_void, *const c_char),
}

/// `MkxpzHostEvent` from the old host ABI: what the engine calls.
#[repr(C)]
pub struct HostEvent {
    create: unsafe extern "C" fn() -> *mut c_void,
    destroy: unsafe extern "C" fn(*mut c_void),
    process: unsafe extern "C" fn(*mut c_void, *const EngineData),
    cleanup: unsafe extern "C" fn(*mut c_void),
    request: unsafe extern "C" fn(*mut c_void, i32, i32, i32, *const c_char),
    fullscreen: unsafe extern "C" fn(*mut c_void) -> i32,
    show_cursor: unsafe extern "C" fn(*mut c_void) -> i32,
    notify_frame: unsafe extern "C" fn(*mut c_void),
    notify_game_screen: unsafe extern "C" fn(*mut c_void, i32, i32, i32, i32),
    take_text: unsafe extern "C" fn(*mut c_void, *mut c_char, i32) -> i32,
    user: *mut c_void,
}

/// The table the engine reads its event loop through.
pub const HOST_EVENT: HostEvent = HostEvent {
    create,
    destroy,
    process,
    cleanup,
    request,
    fullscreen,
    show_cursor,
    notify_frame,
    notify_game_screen,
    take_text,
    user: std::ptr::null_mut(),
};

/// One finger: where it touched, in the drawable's pixels, and whether it is
/// down (`EventThread::FingerState`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Finger {
    pub down: bool,
    pub x: i32,
    pub y: i32,
}

/// The loop's state: everything that outlives one iteration and is read from
/// more than one thread.
pub struct EventLoop {
    /// The engine's own messages: posted from the RGSS thread, handled here.
    pending: Mutex<VecDeque<MkxpzEvent>>,
    /// What a game's text field collected (`Input.getText` empties it).
    text: Mutex<String>,
    /// `Graphics#fullscreen` as the loop applied it.
    fullscreen: AtomicBool,
    /// `Graphics#show_cursor`.
    show_cursor: AtomicBool,
    /// Whether the frame counter is on (`fps.sendUpdates`).
    fps: AtomicBool,
    /// The fingers down on the window.
    touch: Mutex<[Finger; MAX_FINGERS]>,
}

impl Default for EventLoop {
    fn default() -> Self {
        Self {
            pending: Mutex::new(VecDeque::new()),
            text: Mutex::new(String::new()),
            fullscreen: AtomicBool::new(false),
            show_cursor: AtomicBool::new(false),
            fps: AtomicBool::new(false),
            touch: Mutex::new([Finger::default(); MAX_FINGERS]),
        }
    }
}

impl EventLoop {
    /// Puts one of the engine's own messages in the queue and wakes the loop.
    fn post(&self, event: MkxpzEvent) {
        self.pending
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .push_back(event);
        // The loop may be blocked waiting for the host; ask it to look again.
        window::wake_engine();
    }

    /// Takes the oldest message the engine queued for itself.
    fn take(&self) -> Option<MkxpzEvent> {
        self.pending
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .pop_front()
    }

    fn clear(&self) {
        self.pending
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .clear();
        self.text
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .clear();
    }

    /// Appends typed text while the field has room (as the C++ buffer did).
    fn push_text(&self, typed: &str) {
        let mut buffer = self
            .text
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        if buffer.len() < TEXT_LIMIT {
            buffer.push_str(typed);
        }
    }

    /// Hands out what the field collected and empties it.
    fn take_text(&self) -> String {
        std::mem::take(
            &mut *self
                .text
                .lock()
                .unwrap_or_else(|poison| poison.into_inner()),
        )
    }

    /// One finger's phase, in the drawable's pixels.
    fn touch(&self, event: &MkxpzEvent, window: (i32, i32)) {
        let finger = event.id as i32;
        if !(0..MAX_FINGERS as i32).contains(&finger) {
            return;
        }
        let mut fingers = self
            .touch
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let slot = &mut fingers[finger as usize];
        match event.kind {
            window::FINGER_DOWN | window::FINGER_MOTION => {
                *slot = Finger {
                    down: true,
                    x: scaled(event.values[0], window.0),
                    y: scaled(event.values[1], window.1),
                };
            }
            window::FINGER_UP => *slot = Finger::default(),
            _ => {}
        }
    }

    /// The fingers down now (the engine's own copy of them).
    pub fn fingers(&self) -> [Finger; MAX_FINGERS] {
        *self
            .touch
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }
}

/// A touch's position across the window (0..1) in drawable pixels, as the C++
/// cast did: `(int)(value * extent)`.
fn scaled(value: f64, extent: i32) -> i32 {
    (value * f64::from(extent)) as i32
}

/// What the loop keeps for the length of one run: its view of the
/// configuration and of the engine's flags.
struct View {
    /// `Config::fullscreen`, as last applied.
    fullscreen: bool,
    /// `Config::anyAltToggleFS`: the fullscreen toggle wants Alt, not Shift.
    alt_modifier: bool,
    /// Whether the frame counter shows (`Config::displayFPS`, F2).
    displaying_fps: bool,
    /// `Config::printFPS`: log every frame's rate.
    print_fps: bool,
    /// `Config::enableReset`: F12 resets the game.
    enable_reset: bool,
    /// `Config::enableSettings`: F1 asks for the settings menu.
    enable_settings: bool,
    /// Whether `SharedState` exists yet.
    have_shared_state: bool,
    /// `Config::windowTitle`, kept current by a rename.
    title: String,
    /// The title the frame counter wants, while it cannot be set.
    pending_title: String,
    have_pending_title: bool,
    /// The pointer is over the window.
    cursor_in_window: bool,
    window_focused: bool,
    /// The game's rectangle on screen: x, y, width, height.
    game: [i32; 4],
    /// Where the pointer last moved, for showing the cursor over the game.
    pointer: (i32, i32),
    /// The cursor's idle timer fired (the pointer moved since it was hidden).
    cursor_timer: bool,
    /// The window's size, for a touch's fractions.
    window: (i32, i32),
    /// Stop the loop.
    terminate: bool,
    /// F12 is down and the reset was asked for.
    resetting: bool,
}

/// Whether the pointer shows: over the game only while the player asked for it
/// (or just moved it), anywhere else always. `in_window` is the window's focus
/// and the pointer's presence, combined the way each event combined them (the
/// C++ passed only the presence on a mouse motion).
fn cursor_visible(in_window: bool, pointer: (i32, i32), game: [i32; 4], show_cursor: bool) -> bool {
    let in_screen = pointer.0 >= game[0]
        && pointer.1 >= game[1]
        && pointer.0 < game[0] + game[2]
        && pointer.1 < game[1] + game[3];
    if in_window && in_screen {
        show_cursor
    } else {
        true
    }
}

/// `copyWithNewlines`: the same text with a newline every `limit` characters,
/// inserted on spaces and tabs only (the message box's own wrapping).
pub fn copy_with_newlines(input: &str, limit: usize) -> String {
    let mut output = String::with_capacity(input.len() + input.len() / limit.max(1));
    let mut no_newline = 0usize;
    for character in input.chars() {
        if (character == ' ' || character == '\t') && no_newline >= limit {
            output.push('\n');
            no_newline = 0;
        } else {
            output.push(character);
            if character == '\n' {
                no_newline = 0;
            } else {
                no_newline += 1;
            }
        }
    }
    output
}

/// The title the frame counter asks for.
fn fps_title(title: &str, fps: i32) -> String {
    format!("{title} - {fps} FPS")
}

/// An event's own text (`MkxpzEvent::text`), NUL-terminated UTF-8.
fn event_text(event: &MkxpzEvent) -> String {
    let bytes: Vec<u8> = event
        .text
        .iter()
        .take_while(|byte| **byte != 0)
        .map(|byte| *byte as u8)
        .collect();
    String::from_utf8_lossy(&bytes).into_owned()
}

unsafe fn c_text(text: *const c_char) -> String {
    if text.is_null() {
        return String::new();
    }
    // SAFETY: the caller passes a NUL-terminated string.
    unsafe { CStr::from_ptr(text) }
        .to_string_lossy()
        .into_owned()
}

/* ---- the engine's table ------------------------------------------------- */

unsafe extern "C" fn create() -> *mut c_void {
    Box::into_raw(Box::new(EventLoop::default())).cast()
}

unsafe extern "C" fn destroy(state: *mut c_void) {
    if !state.is_null() {
        // SAFETY: `create` handed this pointer out and `destroy` is called once.
        drop(unsafe { Box::from_raw(state.cast::<EventLoop>()) });
    }
}

unsafe extern "C" fn process(state: *mut c_void, engine: *const EngineData) {
    if state.is_null() || engine.is_null() {
        return;
    }
    // SAFETY: both pointers come from the calls above and from the engine.
    let (state, engine) = unsafe { (&*state.cast::<EventLoop>(), &*engine) };
    // Never unwind into C++, and never leave the engine's threads halted.
    if let Err(panic) = catch_unwind(AssertUnwindSafe(|| run(state, engine))) {
        let message = panic
            .downcast_ref::<&str>()
            .map(|text| (*text).to_string())
            .or_else(|| panic.downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "unknown panic".to_string());
        crate::host::log(&format!("event loop panicked: {message}"));
        // SAFETY: the run's sync state, valid for the call (the engine keeps it
        // for as long as the loop runs).
        if let Some(sync) = unsafe { engine.sync.as_ref() } {
            sync.resume();
        }
    }
}

unsafe extern "C" fn cleanup(state: *mut c_void) {
    if state.is_null() {
        return;
    }
    // SAFETY: the loop's handle, as above.
    unsafe { &*state.cast::<EventLoop>() }.clear();
}

unsafe extern "C" fn request(state: *mut c_void, op: i32, a: i32, b: i32, text: *const c_char) {
    if state.is_null() {
        return;
    }
    // SAFETY: the loop's handle, as above; `text` is NUL-terminated or NULL.
    let state = unsafe { &*state.cast::<EventLoop>() };
    if op == request::SET_FULLSCREEN && (a != 0) == state.fullscreen.load(Ordering::SeqCst) {
        return;
    }
    // A stop is the host's own quit event, as the C++ posted it; every other
    // request is one of the engine's messages.
    let mut event = MkxpzEvent::with(if op == request::QUIT {
        window::QUIT
    } else {
        window::ENGINE
    });
    event.a = op;
    event.b = a;
    event.c = b;
    if !text.is_null() {
        // SAFETY: as above.
        event.text(&unsafe { c_text(text) });
    }
    state.post(event);
}

unsafe extern "C" fn fullscreen(state: *mut c_void) -> i32 {
    if state.is_null() {
        return 0;
    }
    // SAFETY: the loop's handle, as above.
    c_int::from(
        unsafe { &*state.cast::<EventLoop>() }
            .fullscreen
            .load(Ordering::SeqCst),
    )
}

unsafe extern "C" fn show_cursor(state: *mut c_void) -> i32 {
    if state.is_null() {
        return 0;
    }
    // SAFETY: the loop's handle, as above.
    c_int::from(
        unsafe { &*state.cast::<EventLoop>() }
            .show_cursor
            .load(Ordering::SeqCst),
    )
}

unsafe extern "C" fn notify_frame(state: *mut c_void) {
    if state.is_null() {
        return;
    }
    // SAFETY: the loop's handle, as above.
    let state = unsafe { &*state.cast::<EventLoop>() };
    if !state.fps.load(Ordering::SeqCst) {
        return;
    }
    let mut event = MkxpzEvent::with(window::ENGINE);
    event.a = UPDATE_FPS;
    event.b = graphics_host::average_fps().round() as i32;
    state.post(event);
}

unsafe extern "C" fn notify_game_screen(
    state: *mut c_void,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
) {
    if state.is_null() {
        return;
    }
    // SAFETY: the loop's handle, as above.
    let mut event = MkxpzEvent::with(window::ENGINE);
    event.a = UPDATE_SCREEN_RECT;
    event.b = x;
    event.c = y;
    event.d = width;
    event.values[0] = f64::from(height);
    unsafe { &*state.cast::<EventLoop>() }.post(event);
}

unsafe extern "C" fn take_text(state: *mut c_void, buffer: *mut c_char, capacity: i32) -> i32 {
    if state.is_null() || buffer.is_null() || capacity <= 0 {
        return 0;
    }
    // SAFETY: the loop's handle, as above; the caller passes a writable buffer
    // of `capacity` bytes.
    let text = unsafe { &*state.cast::<EventLoop>() }.take_text();
    let bytes = text.as_bytes();
    let length = bytes.len().min(capacity as usize - 1);
    unsafe {
        std::ptr::copy_nonoverlapping(bytes.as_ptr().cast::<c_char>(), buffer, length);
        *buffer.add(length) = 0;
    }
    length as i32
}

/* ---- what the engine's own modules ask of the loop ----------------------
 *
 * The graphics engine (`graphics_engine.rs`) makes the same calls `Graphics`
 * made on `EventThread`, through this crate's table. The handle is the loop's
 * state `EventThread` created. */

/// `EventThread::takeText`: what the game's field collected, kept for the
/// caller until the next take (the C++'s `takenText` member was this).
pub(crate) fn take_text_now(state: *mut c_void) -> *const c_char {
    static TAKEN: Mutex<Option<std::ffi::CString>> = Mutex::new(None);
    let mut taken = TAKEN.lock().unwrap_or_else(|poison| poison.into_inner());
    let text = if state.is_null() {
        String::new()
    } else {
        // SAFETY: the loop's handle, live while the game runs.
        unsafe { &*state.cast::<EventLoop>() }.take_text()
    };
    *taken = std::ffi::CString::new(text.replace('\0', " ")).ok();
    taken
        .as_ref()
        .map_or(std::ptr::null(), |text| text.as_ptr())
}

/// `EventThread::notifyFrame`.
pub(crate) fn notice_frame(state: *mut c_void) {
    // SAFETY: the handle is the run's, live while the game runs.
    unsafe { (HOST_EVENT.notify_frame)(state) };
}

/// `EventThread::notifyGameScreenChange`.
pub(crate) fn notice_game_screen(state: *mut c_void, x: i32, y: i32, width: i32, height: i32) {
    // SAFETY: as above.
    unsafe { (HOST_EVENT.notify_game_screen)(state, x, y, width, height) };
}

/// One of the engine's own requests (`EventThread::request`).
pub(crate) fn send_request(state: *mut c_void, op: i32, a: i32, b: i32) {
    // SAFETY: as above; there is no text for these requests.
    unsafe { (HOST_EVENT.request)(state, op, a, b, std::ptr::null()) };
}

/// One of the engine's own requests that carries a text: `window_title=`'s new
/// title and the message a box shows (`EventThread::request` from C++ was this
/// one call).
pub(crate) fn send_request_text(state: *mut c_void, op: i32, a: i32, b: i32, text: &str) {
    // SAFETY: the table is the host's; the text is NUL-terminated for the call
    // (an interior NUL cuts it, as a C string did).
    unsafe { (HOST_EVENT.request)(state, op, a, b, c_string(text).as_ptr()) };
}

/// `EventThread::getFullscreen`.
pub(crate) fn is_fullscreen(state: *mut c_void) -> bool {
    // SAFETY: as above.
    unsafe { (HOST_EVENT.fullscreen)(state) != 0 }
}

/// `EventThread::getShowCursor`.
pub(crate) fn cursor_state(state: *mut c_void) -> bool {
    // SAFETY: as above.
    unsafe { (HOST_EVENT.show_cursor)(state) != 0 }
}

/* ---- the run's loop, performed by the start-up -------------------------
 *
 * `main.cpp` used to create the loop's state, fill the engine's own data from
 * the C++ `Config` and run the loop over it. The start-up
 * (`startup_host.rs`) owns that now, and the two callbacks the loop reads —
 * the configuration it starts with and the title a rename writes back — are
 * here, over the host's own configuration (`config_host.rs`). No C++ frame
 * is involved: the loop is Rust and so is everything it reads this way. */

/// The configuration's window title as the loop last handed it out, kept so
/// that the pointer `config` answers stays valid for the call (`Config::
/// windowTitle`'s own text lives in the configuration).
static LOOP_TITLE: Mutex<Option<std::ffi::CString>> = Mutex::new(None);

/// `MkxpzEngineEventData::config`: what `Config` says once, at start-up.
unsafe extern "C" fn engine_config(_rt: *mut c_void, out: *mut EngineConfig) {
    if out.is_null() {
        return;
    }
    let settings = crate::config_host::with_settings(|s| {
        (
            s.fullscreen,
            s.any_alt_toggle_fs,
            s.display_fps,
            s.print_fps,
            s.enable_reset,
            s.enable_settings,
            s.window_title.clone(),
        )
    });
    let (fullscreen, alt, display_fps, print_fps, enable_reset, enable_settings, title) =
        settings.unwrap_or((false, false, false, false, false, false, Vec::new()));
    let title = std::ffi::CString::new(title).unwrap_or_default();
    let pointer = title.as_ptr();
    // The title outlives the lock: its heap buffer does not move.
    *LOOP_TITLE
        .lock()
        .unwrap_or_else(|poison| poison.into_inner()) = Some(title);
    // SAFETY: the caller passed a writable struct.
    unsafe {
        *out = EngineConfig {
            fullscreen: i32::from(fullscreen),
            any_alt_toggle_fs: i32::from(alt),
            display_fps: i32::from(display_fps),
            print_fps: i32::from(print_fps),
            enable_reset: i32::from(enable_reset),
            enable_settings: i32::from(enable_settings),
            // The run exists from the moment its RGSS thread started.
            have_shared_state: i32::from(crate::startup_host::run_active()),
            window_title: pointer,
        }
    };
}

/// `MkxpzEngineEventData::setTitle`: `Config::setWindowTitle`, which is the
/// configuration's own text field (the host's).
unsafe extern "C" fn engine_set_title(_rt: *mut c_void, title: *const c_char) {
    let text = if title.is_null() {
        Vec::new()
    } else {
        // SAFETY: the loop passes a NUL-terminated string.
        unsafe { CStr::from_ptr(title) }.to_bytes().to_vec()
    };
    let Ok(text) = std::ffi::CString::new(text) else {
        return;
    };
    // SAFETY: the table is the host's own; the string lives for the call.
    unsafe {
        (crate::config_host::HOST_CONFIG.set_text)(
            std::ptr::null_mut(),
            crate::config_host::field::WINDOW_TITLE,
            text.as_ptr(),
        )
    };
}

/// The loop's state for one run (`MkxpzHostEvent::create`).
pub(crate) fn create_state() -> *mut c_void {
    // SAFETY: the entry allocates the state and hands out the handle.
    unsafe { create() }
}

/// Frees the loop's state (`MkxpzHostEvent::destroy`).
pub(crate) fn destroy_state(state: *mut c_void) {
    // SAFETY: the handle came from `create_state` and is dropped once.
    unsafe { destroy(state) }
}

/// Drops what is left in the loop (`MkxpzHostEvent::cleanup`).
pub(crate) fn cleanup_state(state: *mut c_void) {
    // SAFETY: the handle is the run's.
    unsafe { cleanup(state) }
}

/// Runs the loop over `sync` until the game ends: `MkxpzHostEvent::process`
/// with the engine's own data filled here (`engine_config`, `engine_set_title`).
pub(crate) fn process_loop(state: *mut c_void, sync: *mut c_void) {
    if state.is_null() || sync.is_null() {
        return;
    }
    let engine = EngineData {
        rt: std::ptr::null_mut(),
        sync: sync.cast(),
        config: engine_config,
        set_title: engine_set_title,
    };
    // SAFETY: both handles are the run's, live for the call.
    unsafe { (HOST_EVENT.process)(state, &engine) };
}

/// Asks the loop to stop (`EventThread::requestTerminate`).
pub(crate) fn request_termination(state: *mut c_void) {
    // SAFETY: the handle is the run's; a quit carries no text.
    unsafe { (HOST_EVENT.request)(state, request::QUIT, 0, 0, std::ptr::null()) };
}

/// Asks the run to reset (F12's path), for a host with no keyboard: the RGSS
/// thread resets the game at its next frame boundary. A no-op before a run.
///
/// The two flags are F12's press **and release** in one call: a host with no
/// keyboard does not hold the key. That matters, because the graphics reset
/// that follows the request repaints until `RESET_FINISH` says the key was let
/// go (`graphics_engine::reset`) — and with the key "held" forever the RGSS
/// thread would repaint instead of running the game again. The key path
/// (`handle_key_down`/`handle_key_up`) still writes them separately.
pub fn request_reset() {
    let Some((sync, _event)) = crate::engine::current_run() else {
        return;
    };
    // SAFETY: the handle is the run's, and the two flags are the run's own
    // (written exactly as the F12 key path writes them).
    unsafe {
        (crate::sync_host::HOST_SYNC.set_flag)(sync, crate::sync_host::flag::RESET, 1);
        (crate::sync_host::HOST_SYNC.set_flag)(sync, crate::sync_host::flag::RESET_FINISH, 1);
    }
}

/* ---- the loop ----------------------------------------------------------- */

fn run(state: &EventLoop, engine: &EngineData) {
    let Some(mut pump) = Pump::begin(state, engine) else {
        return;
    };
    while pump.turn(state, engine, true) {}
    pump.finish();
}

/// The loop's state between turns: the native loop turns it until it ends;
/// a host that steps the engine itself (the WASI guest) turns it once per
/// frame without waiting for events.
pub(crate) struct Pump<'a> {
    sync: &'a EngineSync,
    view: View,
    /// The last non-blocking turn found no event.
    idle: bool,
}

impl<'a> Pump<'a> {
    /// Reads the configuration and posts the window's size: what the loop did
    /// before its first event. `None` without a sync state.
    pub(crate) fn begin(state: &EventLoop, engine: &'a EngineData) -> Option<Self> {
        // SAFETY: the run's sync state, created with it and freed after this loop.
        let Some(sync) = (unsafe { engine.sync.as_ref() }) else {
            crate::host::log("event loop: the engine passed no sync state");
            return None;
        };
        // SAFETY: the engine's configuration accessor, valid for the call.
        let mut config = EngineConfig::default();
        unsafe { (engine.config)(engine.rt, &mut config) };

        let mut view = View {
            fullscreen: config.fullscreen != 0,
            alt_modifier: config.any_alt_toggle_fs != 0,
            displaying_fps: config.display_fps != 0,
            print_fps: config.print_fps != 0,
            enable_reset: config.enable_reset != 0,
            enable_settings: config.enable_settings != 0,
            have_shared_state: config.have_shared_state != 0,
            // SAFETY: the accessor's title lives until the loop returns.
            title: unsafe { c_text(config.window_title) },
            pending_title: String::new(),
            have_pending_title: false,
            cursor_in_window: false,
            window_focused: true,
            game: [0; 4],
            pointer: (0, 0),
            cursor_timer: false,
            window: (0, 0),
            terminate: false,
            resetting: false,
        };
        state.fullscreen.store(view.fullscreen, Ordering::SeqCst);
        if view.displaying_fps || view.print_fps {
            state.fps.store(true, Ordering::SeqCst);
        }

        {
            let drawable = window::drawable();
            view.window = drawable;
            // The window exists before this loop: post its size once so the
            // renderer does not keep the default 640x480. The window's size and the
            // drawable's are the same here, as they were.
            sync.post_size(sync_host::size::WINDOW, drawable.0, drawable.1);
            sync.post_size(sync_host::size::DRAWABLE, drawable.0, drawable.1);
        }

        window::request_text_input(false);
        state.take_text();

        Some(Self {
            sync,
            view,
            idle: false,
        })
    }

    /// Handles the engine's messages and the events queued so far (waiting
    /// for one when `block`). `false` once the loop has to end.
    pub(crate) fn turn(&mut self, state: &EventLoop, engine: &EngineData, block: bool) -> bool {
        let sync = self.sync;
        self.idle = false;
        let view = &mut self.view;

        // The engine's own messages first: they are cheap and the host may be
        // blocked on nothing.
        while let Some(message) = state.take() {
            if message.kind == window::QUIT {
                view.terminate = true;
                return false;
            }
            match message.a {
                request::SET_CURSOR_VISIBLE if message.kind == window::ENGINE => {
                    state.show_cursor.store(message.b != 0, Ordering::SeqCst);
                    focused_cursor(state, view);
                    continue;
                }
                UPDATE_SCREEN_RECT if message.kind == window::ENGINE => {
                    view.game = [message.b, message.c, message.d, message.values[0] as i32];
                    focused_cursor(state, view);
                    continue;
                }
                _ => {}
            }
            handle_message(state, view, sync, engine, &message);
        }

        if view.terminate {
            return false;
        }

        let Some(event) = window::wait_event(if block { -1 } else { 0 }) else {
            self.idle = true;
            return !view.terminate;
        };
        if event.kind == window::NONE {
            return true;
        }

        // Susanoo sees every event first (on-screen pad, overlays).
        if crate::engine::filter_event(&event) {
            return true;
        }

        if handle_app_event(sync, &event) {
            return true;
        }

        match event.kind {
            window::WINDOW => handle_window_event(state, view, sync, &event),
            window::TEXT => state.push_text(&event_text(&event)),
            window::QUIT => {
                view.terminate = true;
                crate::host::log("EventThread termination requested");
            }
            window::KEY_DOWN => handle_key_down(state, view, sync, &event),
            window::KEY_UP => handle_key_up(view, sync, &event),
            window::PAD_ADDED => crate::host::log("input: controller connected"),
            window::PAD_REMOVED => {
                crate::host::log("input: controller disconnected");
                devices::reset_hook();
            }
            window::MOUSE_MOTION => {
                view.pointer = (event.a, event.b);
                view.cursor_timer = true;
                // The pointer's presence only: a mouse motion did not look at
                // the focus (as the C++ did not).
                update_cursor(state, view, view.cursor_in_window);
            }
            window::FINGER_DOWN | window::FINGER_MOTION | window::FINGER_UP => {
                state.touch(&event, view.window);
            }
            _ => {}
        }
        !view.terminate
    }

    /// Handles everything queued now, without waiting. `false` once the loop
    /// has to end.
    #[cfg(target_os = "wasi")]
    pub(crate) fn drain(&mut self, state: &EventLoop, engine: &EngineData) -> bool {
        loop {
            if !self.turn(state, engine, false) {
                return false;
            }
            if self.idle {
                return true;
            }
        }
    }

    /// The loop is over.
    pub(crate) fn finish(&self) {
        // Just in case.
        self.sync.resume();
    }
}

/// The app's lifecycle, as the host's event loop delivers it.
fn handle_app_event(sync: &EngineSync, event: &MkxpzEvent) -> bool {
    match event.kind {
        window::APP_WILL_ENTER_BACKGROUND => {
            crate::host::log("app: will enter the background");
            // The RGSS and audio threads stop, and this blocks until the RGSS
            // thread reported itself asleep (the C++ `haltThreads`).
            sync.halt();
            true
        }
        window::APP_DID_ENTER_BACKGROUND => {
            crate::host::log("app: did enter the background");
            true
        }
        window::APP_WILL_ENTER_FOREGROUND => {
            crate::host::log("app: will enter the foreground");
            true
        }
        window::APP_DID_ENTER_FOREGROUND => {
            crate::host::log("app: did enter the foreground");
            sync.resume();
            true
        }
        window::APP_TERMINATING => {
            crate::host::log("app: terminating");
            true
        }
        window::APP_LOW_MEMORY => {
            crate::host::log("app: low memory");
            true
        }
        _ => false,
    }
}

fn handle_window_event(state: &EventLoop, view: &mut View, sync: &EngineSync, event: &MkxpzEvent) {
    match event.a {
        window::WINDOWEVENT_SIZE_CHANGED => {
            view.window = (event.b, event.c);
            // The window's own size, and the drawable's, which the engine's
            // resize check polls; the host reads the drawable itself.
            let drawable = window::drawable();
            sync.post_size(sync_host::size::WINDOW, event.b, event.c);
            sync.post_size(sync_host::size::DRAWABLE, drawable.0, drawable.1);
            devices::reset_hook();
        }
        window::WINDOWEVENT_ENTER => {
            view.cursor_in_window = true;
            focused_cursor(state, view);
        }
        window::WINDOWEVENT_LEAVE => {
            view.cursor_in_window = false;
            focused_cursor(state, view);
        }
        window::WINDOWEVENT_CLOSE => view.terminate = true,
        window::WINDOWEVENT_FOCUS_GAINED => {
            view.window_focused = true;
            focused_cursor(state, view);
        }
        window::WINDOWEVENT_FOCUS_LOST => {
            view.window_focused = false;
            focused_cursor(state, view);
            devices::reset_hook();
        }
        _ => {}
    }
}

fn handle_key_down(state: &EventLoop, view: &mut View, sync: &EngineSync, event: &MkxpzEvent) {
    let key = event.a;
    let alt = (event.c & (MOD_LALT | MOD_RALT)) != 0;
    let shift = (event.c & (MOD_LSHIFT | MOD_RSHIFT)) != 0;
    let toggle_modifier = if view.alt_modifier { alt } else { shift };

    if key == KEY_RETURN && toggle_modifier {
        set_fullscreen(state, view, !view.fullscreen);
        if !view.fullscreen && view.have_pending_title {
            window::request_title(&view.pending_title);
            view.pending_title.clear();
            view.have_pending_title = false;
        }
        return;
    }

    if key == KEY_F1 && view.enable_settings {
        if !view.have_shared_state {
            return;
        }
        crate::host::log("EventThread: no settings menu in the engine");
    }

    if key == KEY_F2 {
        if !view.displaying_fps {
            state.fps.store(true, Ordering::SeqCst);
            view.displaying_fps = true;
        } else {
            view.displaying_fps = false;
            if !view.print_fps {
                state.fps.store(false, Ordering::SeqCst);
            }
            if view.fullscreen {
                // Prevent fullscreen flicker.
                view.pending_title = view.title.clone();
                view.have_pending_title = true;
            } else {
                window::request_title(&view.title);
            }
        }
        return;
    }

    if key == KEY_F12 {
        if !view.enable_reset || view.resetting {
            return;
        }
        view.resetting = true;
        // F12 is down: the RGSS thread resets at its next check (the release
        // clears `RESET` and sets `RESET_FINISH`, as the C++ did).
        sync.set_flag(sync_host::flag::RESET, true);
        sync.set_flag(sync_host::flag::RESET_FINISH, false);
    }
}

fn handle_key_up(view: &mut View, sync: &EngineSync, event: &MkxpzEvent) {
    if event.a != KEY_F12 || !view.enable_reset {
        return;
    }
    view.resetting = false;
    // `RESET` is left alone (the RGSS thread clears it) and its release is
    // announced, as the C++ did.
    sync.set_flag(sync_host::flag::RESET_FINISH, true);
}

/// Applies a fullscreen switch: the host's window call and the loop's state.
fn set_fullscreen(state: &EventLoop, view: &mut View, mode: bool) {
    window::request_fullscreen(mode);
    view.fullscreen = mode;
    state.fullscreen.store(mode, Ordering::SeqCst);
}

/// Shows or hides the pointer, as `EventThread::updateCursorState` did.
fn update_cursor(state: &EventLoop, view: &View, in_window: bool) {
    window::request_show_cursor(cursor_visible(
        in_window,
        view.pointer,
        view.game,
        state.show_cursor.load(Ordering::SeqCst) || view.cursor_timer,
    ));
}

/// The window's focus and the pointer's presence together: what every call
/// site but a mouse motion passes.
fn focused_cursor(state: &EventLoop, view: &View) {
    update_cursor(state, view, view.cursor_in_window && view.window_focused);
}

/// The engine's own queued messages.
fn handle_message(
    state: &EventLoop,
    view: &mut View,
    sync: &EngineSync,
    engine: &EngineData,
    event: &MkxpzEvent,
) {
    match event.a {
        request::SET_FULLSCREEN => set_fullscreen(state, view, event.b != 0),

        request::WIN_RESIZE => {
            // On Android the window always fills the surface: asking for a size
            // would shrink the picture.
            if !cfg!(target_os = "android") {
                window::request_resize(event.b, event.c);
            }
            sync.set_flag(sync_host::flag::WINDOW_ADJUST, false);
        }

        request::WIN_REPOSITION => {
            window::request_reposition(event.b, event.c);
            sync.set_flag(sync_host::flag::WINDOW_ADJUST, false);
        }

        request::WIN_CENTER => {
            window::request_center();
            sync.set_flag(sync_host::flag::WINDOW_ADJUST, false);
        }

        request::WIN_RENAME => {
            // The title is copied into the event's own text.
            let title = event_text(event);
            view.title = title.clone();
            let c_title = c_string(&title);
            // SAFETY: the engine's title entry, valid for the call.
            unsafe { (engine.set_title)(engine.rt, c_title.as_ptr()) };
            window::request_title(&title);
        }

        request::TEXT_MODE => {
            window::request_text_input(event.b != 0);
            state.take_text();
        }

        request::MESSAGE_BOX => {
            let message = copy_with_newlines(&event_text(event), 70);
            window::show_message(&view.title, &message);
        }

        request::SET_CURSOR_VISIBLE => {
            // Handled where the loop drains its queue, which owns show_cursor.
        }

        request::SETTINGS => crate::host::log("EventThread: no settings menu in the engine"),

        UPDATE_FPS => {
            if view.print_fps {
                crate::host::log(&format!("FPS: {}", event.b));
            }
            let title = fps_title(&view.title, event.b);
            if !view.fullscreen && !view.have_pending_title {
                window::request_title(&title);
            } else {
                view.pending_title = title;
                view.have_pending_title = true;
            }
        }

        UPDATE_SCREEN_RECT => {
            // Handled where the cursor state is updated.
        }

        _ => {}
    }
}

/// A title as a NUL-terminated C string for the engine's `setTitle` entry.
fn c_string(text: &str) -> std::ffi::CString {
    std::ffi::CString::new(text.replace('\0', " ")).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_engine_table_is_two_handles_and_two_calls() {
        // `MkxpzEngineEventData`: the RGSSThreadData, the run's sync state and
        // the two accessors that are still the engine's (`config`, `setTitle`).
        assert_eq!(
            std::mem::size_of::<EngineData>(),
            4 * std::mem::size_of::<*const c_void>()
        );
    }

    #[test]
    fn a_message_is_wrapped_on_spaces_after_the_limit() {
        let wrapped = copy_with_newlines("aaa bbb ccc", 3);
        assert_eq!(wrapped, "aaa\nbbb\nccc");
        // A tab counts as a place to break, and the break replaces it.
        assert_eq!(copy_with_newlines("aaa\tbbb", 3), "aaa\nbbb");
        // A newline in the text resets the count.
        assert_eq!(copy_with_newlines("aa\nbbbb", 3), "aa\nbbbb");
        // No break inside a word that is longer than the limit.
        assert_eq!(copy_with_newlines("aaaaaa bb", 3), "aaaaaa\nbb");
    }

    #[test]
    fn the_cursor_shows_over_the_game_only_when_it_was_asked_for() {
        let game = [100, 100, 200, 200];
        // Over the game and not asked for: it hides.
        assert!(!cursor_visible(true, (150, 150), game, false));
        // Over the game and asked for: it shows.
        assert!(cursor_visible(true, (150, 150), game, true));
        // Outside the game: it always shows.
        assert!(cursor_visible(true, (10, 10), game, false));
        // The window lost the focus: it shows, as the C++ did.
        assert!(cursor_visible(false, (150, 150), game, false));
        // The game's rectangle is half open at its far edge.
        assert!(cursor_visible(true, (300, 300), game, false));
        assert!(!cursor_visible(true, (299, 299), game, false));
    }

    #[test]
    fn the_frame_counter_names_the_title() {
        assert_eq!(fps_title("Game", 40), "Game - 40 FPS");
    }

    #[test]
    fn a_touch_becomes_drawable_pixels() {
        assert_eq!(scaled(0.25, 640), 160);
        assert_eq!(scaled(0.75, 480), 360);
        assert_eq!(scaled(1.0, 480), 480);
    }

    #[test]
    fn the_four_fingers_keep_their_own_position() {
        let state = EventLoop::default();
        let mut down = MkxpzEvent::with(window::FINGER_DOWN);
        down.id = 2;
        down.values[0] = 0.5;
        down.values[1] = 0.25;
        state.touch(&down, (640, 480));
        assert_eq!(
            state.fingers()[2],
            Finger {
                down: true,
                x: 320,
                y: 120
            }
        );
        // A fifth finger is not one the engine tracks.
        let mut fifth = down;
        fifth.id = MAX_FINGERS as i64;
        fifth.values[0] = 0.75;
        state.touch(&fifth, (640, 480));
        assert_eq!(state.fingers()[2].x, 320);

        let mut up = MkxpzEvent::with(window::FINGER_UP);
        up.id = 2;
        state.touch(&up, (640, 480));
        assert_eq!(state.fingers()[2], Finger::default());
    }

    #[test]
    fn the_text_field_stops_at_its_limit_and_empties_on_take() {
        let state = EventLoop::default();
        state.push_text(&"x".repeat(TEXT_LIMIT - 1));
        state.push_text("tail");
        assert_eq!(state.take_text().len(), TEXT_LIMIT - 1 + 4);
        assert!(state.take_text().is_empty());
        // Over the limit the buffer takes nothing more.
        let state = EventLoop::default();
        state.push_text(&"y".repeat(TEXT_LIMIT + 10));
        state.push_text("more");
        assert_eq!(state.take_text().len(), TEXT_LIMIT + 10);
    }
}

/// The WASI guest's loop: the same handling as the native loop, turned once
/// per frame by the guest's step instead of waiting on its own thread.
#[cfg(target_os = "wasi")]
pub(crate) struct GuestPump {
    pump: Pump<'static>,
    engine: &'static EngineData,
    state: &'static EventLoop,
}

/// Starts the guest's loop over the run's handles. `None` without them.
#[cfg(target_os = "wasi")]
pub(crate) fn guest_pump(sync: *mut c_void, state: *mut c_void) -> Option<GuestPump> {
    if sync.is_null() || state.is_null() {
        return None;
    }
    // The run lives as long as the module: the guest runs one game and its
    // handles are never freed, so leaking the loop's view of them is sound.
    let engine: &'static EngineData = Box::leak(Box::new(EngineData {
        rt: std::ptr::null_mut(),
        sync: sync.cast(),
        config: engine_config,
        set_title: engine_set_title,
    }));
    // SAFETY: `state` is the run's loop state (`create_state`), never freed.
    let state: &'static EventLoop = unsafe { &*state.cast::<EventLoop>() };
    let pump = Pump::begin(state, engine)?;
    Some(GuestPump {
        pump,
        engine,
        state,
    })
}

/// Handles everything queued since the last frame. `false` once the game was
/// asked to end.
#[cfg(target_os = "wasi")]
pub(crate) fn guest_drain(pump: &mut GuestPump) -> bool {
    pump.pump.drain(pump.state, pump.engine)
}

/// Asks the run to end from the guest's own step (the host's quit).
#[cfg(target_os = "wasi")]
pub(crate) fn request_termination_now() {
    if let Some((sync, _event)) = crate::engine::current_run() {
        // SAFETY: the run's handle; the flag is the one the native loop sets.
        unsafe { (crate::sync_host::HOST_SYNC.set_flag)(sync, crate::sync_host::flag::TERM, 1) };
    }
}
