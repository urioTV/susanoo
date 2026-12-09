//! The window services the engine asks for, without a window toolkit.
//!
//! Susanoo has no window of its own any more: on Android the host application
//! owns the activity, the `SurfaceView` and the input, and reaches the engine
//! through the JNI session (`engine_jni.rs`). This module is everything the
//! engine still expects from a window, and nothing of the platform leaks into
//! it:
//!
//! * [`MkxpzEvent`]s for the engine, which the engine's own loop
//!   (`event_loop.rs`) pulls from the queue here; the platform pushes them with
//!   [`post`] / [`post_event`];
//! * [`Op`]s for the operations a game asks the window for (a title, the soft
//!   keyboard, fullscreen, the screen staying on); the host polls them, and
//!   the ones a surface cannot honour (a title, a pointer) are dropped;
//! * the sizes and flags the engine reads: the drawable, the display, whether
//!   the keyboard is up, the first frame;
//! * the message box a game may raise: it is not modal here, the text is kept
//!   for the host to show (`nativeTakeError`).

use std::collections::VecDeque;
use std::ffi::c_char;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::Duration;

use crate::events::{Event, TouchPhase};

/// `MkxpzEvent` from the old host ABI.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct MkxpzEvent {
    pub kind: i32,
    pub a: i32,
    pub b: i32,
    pub c: i32,
    pub d: i32,
    pub id: i64,
    pub values: [f64; 4],
    pub text: [c_char; 32],
}

impl Default for MkxpzEvent {
    fn default() -> Self {
        Self {
            kind: 0,
            a: 0,
            b: 0,
            c: 0,
            d: 0,
            id: 0,
            values: [0.0; 4],
            text: [0; 32],
        }
    }
}

impl MkxpzEvent {
    pub(crate) fn with(kind: i32) -> Self {
        Self {
            kind,
            ..Self::default()
        }
    }

    pub(crate) fn text(&mut self, value: &str) {
        let bytes = value.as_bytes();
        let length = bytes.len().min(self.text.len() - 1);
        for (slot, byte) in self.text.iter_mut().zip(&bytes[..length]) {
            *slot = *byte as c_char;
        }
    }
}

/* `MKXPZ_EVENT_*`. */
pub(crate) const NONE: i32 = 0;
pub(crate) const QUIT: i32 = 1;
pub(crate) const APP_WILL_ENTER_BACKGROUND: i32 = 2;
pub(crate) const APP_WILL_ENTER_FOREGROUND: i32 = 3;
pub(crate) const APP_DID_ENTER_FOREGROUND: i32 = 4;
pub(crate) const APP_DID_ENTER_BACKGROUND: i32 = 5;
pub(crate) const APP_TERMINATING: i32 = 6;
pub(crate) const APP_LOW_MEMORY: i32 = 7;
pub(crate) const WINDOW: i32 = 8;
pub(crate) const KEY_DOWN: i32 = 9;
pub(crate) const KEY_UP: i32 = 10;
pub(crate) const TEXT: i32 = 11;
pub(crate) const MOUSE_MOTION: i32 = 12;
pub(crate) const MOUSE_DOWN: i32 = 13;
pub(crate) const MOUSE_UP: i32 = 14;
pub(crate) const MOUSE_WHEEL: i32 = 15;
pub(crate) const FINGER_DOWN: i32 = 16;
pub(crate) const FINGER_MOTION: i32 = 17;
pub(crate) const FINGER_UP: i32 = 18;
pub(crate) const PAD_DOWN: i32 = 19;
pub(crate) const PAD_UP: i32 = 20;
pub(crate) const PAD_AXIS: i32 = 21;
pub(crate) const PAD_ADDED: i32 = 22;
pub(crate) const PAD_REMOVED: i32 = 23;
/// The engine's own message (`MKXPZ_EVENT_ENGINE`): `a` is a request code.
pub(crate) const ENGINE: i32 = 24;
/// The Android system Back button or gesture, once per press. It is its own
/// event, not a key: the pad's B, the keyboard's Escape and this event stay
/// three different sources (`Event::Back`).
pub(crate) const BACK: i32 = 25;

/* `MKXPZ_WINDOWEVENT_*`. */
pub(crate) const WINDOWEVENT_SIZE_CHANGED: i32 = 1;
pub(crate) const WINDOWEVENT_ENTER: i32 = 2;
pub(crate) const WINDOWEVENT_LEAVE: i32 = 3;
pub(crate) const WINDOWEVENT_CLOSE: i32 = 4;
pub(crate) const WINDOWEVENT_FOCUS_GAINED: i32 = 5;
pub(crate) const WINDOWEVENT_FOCUS_LOST: i32 = 6;

/// `MKXPZ_MOD_*`: the modifiers held while a key went down. The host sends the
/// side as the platform reports it; only the two the engine's shortcuts look at
/// have a name here (`engine_jni::modifier_mask`).
pub(crate) const MOD_LSHIFT: i32 = 1;
pub(crate) const MOD_RSHIFT: i32 = 2;
pub(crate) const MOD_LALT: i32 = 16;
pub(crate) const MOD_RALT: i32 = 32;

/* ---- the engine's side ------------------------------------------------- */

/// The host's event queue: the platform pushes, the engine's thread pulls.
struct Queue {
    events: Mutex<VecDeque<MkxpzEvent>>,
    ready: Condvar,
}

static QUEUE: OnceLock<Queue> = OnceLock::new();

fn queue() -> &'static Queue {
    QUEUE.get_or_init(|| Queue {
        events: Mutex::new(VecDeque::new()),
        ready: Condvar::new(),
    })
}

/// Puts one event in the engine's queue.
pub fn post(event: MkxpzEvent) {
    let queue = queue();
    queue
        .events
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .push_back(event);
    queue.ready.notify_all();
}

/// Puts one application event in the engine's queue, translated.
pub fn post_event(event: &Event) {
    for translated in translate(event) {
        post(translated);
    }
}

/// Drops everything queued (the engine is gone).
pub fn clear_events() {
    let queue = queue();
    queue
        .events
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .clear();
}

/// Pops the next event the host queued for the engine, waiting until `timeout_ms`
/// passes (`None`: no timeout at all). The engine's own loop is Rust's too
/// (`event_loop.rs`), so it reads the same queue through here.
pub(crate) fn wait_event(timeout_ms: i32) -> Option<MkxpzEvent> {
    let queue = queue();
    let deadline = (timeout_ms >= 0)
        .then(|| std::time::Instant::now() + Duration::from_millis(timeout_ms as u64));
    let mut events = queue
        .events
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    loop {
        if let Some(event) = events.pop_front() {
            return Some(event);
        }
        events = match deadline {
            None => queue
                .ready
                .wait(events)
                .unwrap_or_else(|poison| poison.into_inner()),
            Some(deadline) => {
                let now = std::time::Instant::now();
                if now >= deadline {
                    return None;
                }
                queue
                    .ready
                    .wait_timeout(events, deadline - now)
                    .unwrap_or_else(|poison| poison.into_inner())
                    .0
            }
        };
    }
}

/// Ends a blocked [`wait_event`] with a `MKXPZ_EVENT_NONE`: the engine's loop
/// asks for this when it queues a request of its own.
pub(crate) fn wake_engine() {
    post(MkxpzEvent::with(NONE));
}

/// The application event an engine event stands for, for the hooks (the
/// keyboard latch reads the same events the engine does).
pub fn application_event(event: &MkxpzEvent) -> Option<Event> {
    match event.kind {
        QUIT => Some(Event::Quit),
        KEY_DOWN | KEY_UP => Some(Event::Key {
            scancode: event.a,
            pressed: event.kind == KEY_DOWN,
            repeat: event.d != 0,
        }),
        TEXT => {
            let bytes: Vec<u8> = event
                .text
                .iter()
                .take_while(|byte| **byte != 0)
                .map(|byte| *byte as u8)
                .collect();
            Some(Event::Text(String::from_utf8_lossy(&bytes).into_owned()))
        }
        FINGER_DOWN | FINGER_MOTION | FINGER_UP => Some(Event::Touch {
            id: event.id as u64,
            phase: match event.kind {
                FINGER_DOWN => TouchPhase::Down,
                FINGER_MOTION => TouchPhase::Motion,
                _ => TouchPhase::Up,
            },
            x: event.values[0] as f32,
            y: event.values[1] as f32,
        }),
        WINDOW => match event.a {
            WINDOWEVENT_SIZE_CHANGED => Some(Event::Resized {
                width: event.b.max(0) as u32,
                height: event.c.max(0) as u32,
            }),
            WINDOWEVENT_FOCUS_GAINED => Some(Event::Focus(true)),
            WINDOWEVENT_FOCUS_LOST => Some(Event::Focus(false)),
            _ => None,
        },
        APP_WILL_ENTER_BACKGROUND => Some(Event::Background(true)),
        APP_DID_ENTER_FOREGROUND => Some(Event::Background(false)),
        BACK => Some(Event::Back),
        PAD_DOWN | PAD_UP => Some(Event::PadButton {
            button: u8::try_from(event.a).ok()?,
            pressed: event.kind == PAD_DOWN,
        }),
        PAD_AXIS => Some(Event::PadAxis {
            axis: u8::try_from(event.a).ok()?,
            value: i16::try_from(event.b).unwrap_or(0),
        }),
        PAD_ADDED => Some(Event::PadAdded {
            name: String::from_utf8_lossy(
                &event
                    .text
                    .iter()
                    .take_while(|byte| **byte != 0)
                    .map(|byte| *byte as u8)
                    .collect::<Vec<u8>>(),
            )
            .into_owned(),
        }),
        PAD_REMOVED => Some(Event::PadRemoved),
        _ => None,
    }
}

/* ---- the platform's window state --------------------------------------- */

/// What the platform told the engine about its surface, and what the engine
/// asked the platform for. It is the platform's, so nothing here blocks: an
/// operation is a value the host polls.
struct Services {
    /// The last drawable size the platform reported, in pixels.
    drawable: (u32, u32),
    /// Whether the engine asked for the soft keyboard.
    keyboard: bool,
    /// The pending soft-keyboard request: -1 none, 0 hide, 1 show.
    ime_request: i32,
    /// The engine asked for the screen to stay on.
    screen_on: bool,
    /// The pending fullscreen request: -1 none, 0 windowed, 1 fullscreen.
    fullscreen: i32,
    /// The engine's message boxes, oldest first (a bounded ring).
    messages: VecDeque<String>,
}

impl Services {
    const fn new() -> Self {
        Self {
            drawable: (0, 0),
            keyboard: false,
            ime_request: -1,
            screen_on: false,
            fullscreen: -1,
            messages: VecDeque::new(),
        }
    }

    /// One of the engine's window operations, kept for the host.
    fn request(&mut self, op: &Op) {
        match op {
            Op::TextInput(on) => {
                self.keyboard = *on;
                self.ime_request = i32::from(*on);
            }
            Op::KeepScreenOn => self.screen_on = true,
            Op::Fullscreen(on) => self.fullscreen = i32::from(*on),
            // The title, the pointer and the window's own geometry are the
            // platform's: the host application owns the window, so there is
            // nothing to do.
            Op::Title(_)
            | Op::Resize(_, _)
            | Op::Reposition(_, _)
            | Op::Center
            | Op::ShowCursor(_) => {}
        }
    }

    /// The drawable size, when the platform reported one.
    fn drawable(&self) -> Option<(i32, i32)> {
        let (width, height) = self.drawable;
        (width > 0 && height > 0).then_some((
            i32::try_from(width).unwrap_or(i32::MAX),
            i32::try_from(height).unwrap_or(i32::MAX),
        ))
    }

    /// A message box for the host to show; the engine does not wait.
    fn message(&mut self, title: &str, body: &str) {
        /// More than this many undisplayed boxes is a game looping its own
        /// errors; the oldest go rather than the memory.
        const KEPT: usize = 8;
        let text = if title.is_empty() {
            body.to_string()
        } else {
            format!("{title}: {body}")
        };
        self.messages.push_back(text);
        while self.messages.len() > KEPT {
            self.messages.pop_front();
        }
    }
}

static SERVICES: Mutex<Services> = Mutex::new(Services::new());

fn services() -> std::sync::MutexGuard<'static, Services> {
    SERVICES.lock().unwrap_or_else(|poison| poison.into_inner())
}

/// A new drawable size from the platform (`surfaceCreated`, `surfaceChanged`):
/// the engine's layout and its touch mapping follow it, and its loop is told
/// with the window event that carries a resize.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub(crate) fn set_drawable(width: u32, height: u32) {
    let changed = {
        let mut state = services();
        let changed = state.drawable != (width, height);
        state.drawable = (width, height);
        changed
    };
    if changed {
        post_event(&Event::Resized { width, height });
    }
}

/// The drawable's size in pixels (`MKXPZ_HOST_LOOP::drawableSize`): the size
/// the platform's surface reported, which is also the size the renderer fits
/// the picture to.
pub(crate) fn drawable() -> (i32, i32) {
    services().drawable().unwrap_or((0, 0))
}

/// The display's size in device pixels (`Graphics.display_width`'s input): the
/// platform's surface is the display, and it publishes its size.
pub(crate) fn display_pixels() -> (i32, i32) {
    drawable()
}

/// The display's refresh rate in Hz, 0 when unknown: the start-up reads it
/// once, for the run. The frame cycle paces by its own clock.
pub(crate) fn refresh_rate_hz() -> i32 {
    // The platform's surface reports no rate the engine could pace by: the
    // frame cycle uses its own clock.
    0
}

/// Whether the on-screen keyboard is up (the engine's own request, honoured by
/// the host).
pub fn keyboard_shown() -> bool {
    services().keyboard
}

/// The pending soft-keyboard request: -1 none, 0 hide, 1 show.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub(crate) fn take_ime_request() -> i32 {
    let mut state = services();
    std::mem::replace(&mut state.ime_request, -1)
}

/// The pending screen-on request, if the engine asked for one.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub(crate) fn take_screen_on() -> bool {
    std::mem::take(&mut services().screen_on)
}

/// The pending fullscreen request: -1 none, 0 windowed, 1 fullscreen.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub(crate) fn take_fullscreen() -> i32 {
    let mut state = services();
    std::mem::replace(&mut state.fullscreen, -1)
}

/// The engine's next undisplayed message, if any.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub(crate) fn take_message() -> Option<String> {
    services().messages.pop_front()
}

/// Forgets the boxes still queued for this run: the terminal cause repeats
/// their text in full and is what the host shows.
#[cfg_attr(target_os = "wasi", allow(dead_code))]
pub(crate) fn clear_messages() {
    services().messages.clear();
}

/* ---- the engine's window operations ------------------------------------ */

/// Asks for the on-screen keyboard (a game's text field).
pub fn request_text_input(on: bool) {
    request(Op::TextInput(on));
}

/// Renames the window (the engine's title, a game's `rename_window`). The host
/// application's window is its own; the request is kept for the log's sake.
pub(crate) fn request_title(title: &str) {
    request(Op::Title(title.to_string()));
}

/// Goes fullscreen or back (`Graphics.fullscreen=`).
pub(crate) fn request_fullscreen(on: bool) {
    request(Op::Fullscreen(on));
}

/// Asks for a window size; the platform always fills its surface.
pub(crate) fn request_resize(width: i32, height: i32) {
    request(Op::Resize(width, height));
}

/// Moves the window's corner to (x, y).
pub(crate) fn request_reposition(x: i32, y: i32) {
    request(Op::Reposition(x, y));
}

/// Centres the window on its monitor.
pub(crate) fn request_center() {
    request(Op::Center);
}

/// Shows or hides the pointer over the window.
pub(crate) fn request_show_cursor(show: bool) {
    request(Op::ShowCursor(show));
}

/// Keeps the screen awake for as long as the game runs: the start-up's
/// screen-saver step.
pub(crate) fn keep_screen_awake() {
    request(Op::KeepScreenOn);
}

/// Marks a message box the engine is about to wait on (`show_message_box`).
///
/// The wait is cleared *before* the box is asked for, on the engine's thread:
/// the box is shown by the host application, and a wait that had not been
/// armed yet would see "no box" and return before the player ever saw the
/// dialog — which is what `msgBoxDone.clear()` did in the C++
/// `EventThread::showMessageBox`.
#[cfg(not(target_os = "wasi"))]
pub(crate) fn message_box_begin() {
    MESSAGE_BOX_DONE.store(false, Ordering::Release);
}

/// A modal message for the player (`SusanooHost::messageBox`).
///
/// The engine blocks in its repaint wait until the box goes away
/// (`ruby_host::show_message_box`). Here no box blocks: the text is kept for
/// the host (`nativeTakeError`), and the wait ends at once, on the message
/// itself — a dialog belongs to the host application, not to the engine's
/// thread.
pub(crate) fn show_message(title: &str, body: &str) {
    crate::host::log(&format!("{title}: {body}"));
    services().message(title, body);
    note_message_box_dismissed();
}

/// Whether the last message box was dismissed (true when there never was one).
///
/// This is the predicate the engine's repaint wait ends on, so the wait is one
/// the player can leave.
pub fn message_box_done() -> bool {
    MESSAGE_BOX_DONE.load(Ordering::Acquire)
}

/// The message box went away (its OK, the system Back, or the window closing).
pub fn note_message_box_dismissed() {
    MESSAGE_BOX_DONE.store(true, Ordering::Release);
    // The engine's loop may be waiting for a window event; a wake makes the
    // next repaint see the flag at once instead of after its delay.
    wake_engine();
}

/// Ends the game: the engine's loop stops and the host returns to its own
/// screens.
pub fn quit() {
    post(MkxpzEvent::with(QUIT));
}

/// Fast-forward, as the host asked for it.
pub fn set_speed(multiplier: f32) {
    crate::engine::set_speed(multiplier);
}

/* ---- the operations ---------------------------------------------------- */

/// Something the engine asked the window to do, for the host to poll.
#[derive(Debug, Clone)]
pub enum Op {
    Title(String),
    Fullscreen(bool),
    Resize(i32, i32),
    Reposition(i32, i32),
    Center,
    ShowCursor(bool),
    TextInput(bool),
    KeepScreenOn,
}

fn request(op: Op) {
    services().request(&op);
}

/* ---- the first frame --------------------------------------------------- */

/// Whether the engine has presented a frame of the game in this run.
///
/// `render::present` is the only place a game's frame reaches the surface, so
/// this is the start-up's real finish line: a host splash must stay up until
/// the first frame, not merely until the engine's thread was spawned. A
/// refresh of the last picture (`present_only`, which is the message box's and
/// the reset's repaint wait) is not a frame of the game and never sets this.
static GAME_FRAME: AtomicBool = AtomicBool::new(false);

/// Whether the engine is presenting a picture of its own in this run (any
/// frame or refresh).
static ENGINE_PICTURE: AtomicBool = AtomicBool::new(false);

/// Whether the message box the engine is waiting on has been dismissed.
static MESSAGE_BOX_DONE: AtomicBool = AtomicBool::new(true);

/// Whether the game's first frame is on the surface.
pub fn game_frame_seen() -> bool {
    GAME_FRAME.load(Ordering::Acquire)
}

/// Whether the engine has put a picture of its own on the surface (a frame of
/// the game or a refresh of the last one).
pub fn engine_picture_seen() -> bool {
    ENGINE_PICTURE.load(Ordering::Acquire)
}

/// Forgets the first frame of the previous run (a new game is starting).
pub fn reset_game_frame() {
    GAME_FRAME.store(false, Ordering::Release);
    ENGINE_PICTURE.store(false, Ordering::Release);
}

/// Called by the renderer after it presented any picture of the engine's.
pub fn note_engine_picture() {
    ENGINE_PICTURE.store(true, Ordering::Release);
}

/// Called by the renderer after it presented a frame of the game: the first
/// one is what tells the host the game is on screen.
pub fn note_game_frame() {
    GAME_FRAME.store(true, Ordering::Release);
}

/* ---- translation ------------------------------------------------------- */

/// The application event(s) one engine event stands for.
fn translate(event: &Event) -> Vec<MkxpzEvent> {
    let mut out = Vec::new();
    match event {
        Event::Quit => out.push(MkxpzEvent::with(QUIT)),
        Event::Background(true) => out.push(MkxpzEvent::with(APP_WILL_ENTER_BACKGROUND)),
        Event::Background(false) => out.push(MkxpzEvent::with(APP_DID_ENTER_FOREGROUND)),
        Event::Focus(gained) => {
            let mut window = MkxpzEvent::with(WINDOW);
            window.a = if *gained {
                WINDOWEVENT_FOCUS_GAINED
            } else {
                WINDOWEVENT_FOCUS_LOST
            };
            out.push(window);
        }
        Event::Resized { width, height } => {
            let mut window = MkxpzEvent::with(WINDOW);
            window.a = WINDOWEVENT_SIZE_CHANGED;
            window.b = *width as i32;
            window.c = *height as i32;
            out.push(window);
        }
        // The modifiers travel in the event the platform sent (`engine_jni`'s
        // `post_key`); this path carries no modifier state of its own.
        Event::Key {
            scancode,
            pressed,
            repeat,
        } => {
            let mut key = MkxpzEvent::with(if *pressed { KEY_DOWN } else { KEY_UP });
            key.a = *scancode;
            key.d = i32::from(*repeat);
            out.push(key);
        }
        Event::Text(text) => {
            let mut event = MkxpzEvent::with(TEXT);
            event.text(text);
            out.push(event);
        }
        Event::Touch { id, phase, x, y } => {
            let mut event = MkxpzEvent::with(match phase {
                TouchPhase::Down => FINGER_DOWN,
                TouchPhase::Motion => FINGER_MOTION,
                TouchPhase::Up => FINGER_UP,
            });
            event.id = *id as i64;
            event.values[0] = f64::from(*x);
            event.values[1] = f64::from(*y);
            out.push(event);
        }
        // The pads come from the platform's own sources: the physical pad
        // reaches the game as its buttons and its left stick, never as a key.
        Event::PadButton { button, pressed } => {
            let mut event = MkxpzEvent::with(if *pressed { PAD_DOWN } else { PAD_UP });
            event.a = i32::from(*button);
            out.push(event);
        }
        Event::PadAxis { axis, value } => {
            let mut event = MkxpzEvent::with(PAD_AXIS);
            event.a = i32::from(*axis);
            event.b = i32::from(*value);
            out.push(event);
        }
        Event::PadAdded { name } => {
            let mut event = MkxpzEvent::with(PAD_ADDED);
            event.text(name);
            out.push(event);
        }
        Event::PadRemoved => out.push(MkxpzEvent::with(PAD_REMOVED)),
        // One semantic event, whatever the platform delivered: the loop reads
        // it as `Event::Back`, never as a key.
        Event::Back => out.push(MkxpzEvent::with(BACK)),
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_drawable_size_reaches_the_engine_as_a_resize() {
        clear_events();
        set_drawable(1080, 2400);
        let event = wait_event(0).expect("a resize was queued");
        assert_eq!(event.kind, WINDOW);
        assert_eq!(event.a, WINDOWEVENT_SIZE_CHANGED);
        assert_eq!((event.b, event.c), (1080, 2400));
        assert_eq!(drawable(), (1080, 2400));
        assert_eq!(display_pixels(), (1080, 2400));

        // The same size is not news.
        clear_events();
        set_drawable(1080, 2400);
        assert!(wait_event(0).is_none());
        clear_events();
    }

    #[test]
    fn the_soft_keyboard_request_is_taken_once() {
        request_text_input(true);
        assert_eq!(take_ime_request(), 1);
        assert_eq!(take_ime_request(), -1, "a request is not repeated");
        request_text_input(false);
        assert_eq!(take_ime_request(), 0);
        assert!(!keyboard_shown());
    }

    #[test]
    fn a_message_box_is_kept_and_never_blocks() {
        // The box queue is process-wide: the engine's tests read it too.
        let _guard = crate::test_lock::the_shared_state();
        clear_messages();
        message_box_begin();
        assert!(!message_box_done());
        assert!(take_message().is_none());

        show_message("RGSS Error", "failed to create bitmap");
        assert!(message_box_done(), "nothing blocks on a host dialog");
        assert_eq!(
            take_message().as_deref(),
            Some("RGSS Error: failed to create bitmap")
        );
        assert!(take_message().is_none(), "a message is taken once");
    }
}
