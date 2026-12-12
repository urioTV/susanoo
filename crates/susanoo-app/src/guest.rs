//! The engine as a WASI guest: one game, stepped one frame at a time by the
//! native host that loaded the module.
//!
//! The native engine runs the game on its own thread and blocks that thread at
//! every frame boundary. A WebAssembly module has one thread and returns to its
//! host only when an export returns, so the game runs on a Ruby fiber instead:
//! [`susanoo_guest_step`] transfers into it, and the frame boundary
//! (`frame_sink::publish`, after the host drew the frame) transfers back to the
//! fiber the step came from. `Fiber#transfer` is used both ways, so a game that
//! calls `Graphics.update` inside a fiber of its own still reaches the host on
//! every frame.
//!
//! Everything the game is — the Ruby heap, the fibers, the scene records, the
//! mixer — lives in the module's linear memory, which is what makes a save
//! state a copy of that memory (plus the host's textures).
//!
//! CRuby's WASI port implements `setjmp` and fiber switches with Asyncify:
//! every call into Ruby happens under `rb_wasm_rt_start`, the loop that
//! performs the unwinds and rewinds. The exports below are that wrapper and
//! nothing more.

use std::cell::{Cell, RefCell};
use std::ffi::{c_char, c_int};

use magnus::{RModule, Ruby, Value, function, prelude::*};

use crate::events::Event;
use crate::events::codec::{self, CodecError};
use crate::startup_host::GuestRun;
use crate::window::{self, MkxpzEvent};

unsafe extern "C" {
    fn susanoo_guest_no_open_files() -> c_int;
    /// `crates/susanoo-guest/scan_state.c`: the collector may be held off from here on.
    fn susanoo_gc_window_arm() -> c_int;
    /// Lets the collector go again once the spill window that held it off is over.
    fn susanoo_gc_window_close() -> c_int;
    fn rb_wasm_get_stack_pointer() -> *mut std::ffi::c_void;

    /// `wasm/runtime.c`: runs `main` inside the Asyncify unwind/rewind loop.
    fn rb_wasm_rt_start(
        main: unsafe extern "C" fn(c_int, *mut *mut c_char) -> c_int,
        argc: c_int,
        argv: *mut *mut c_char,
    ) -> c_int;
}

/// The mixer's rate: the libretro host's, 48 kHz.
pub const SAMPLE_RATE: u32 = 48_000;

/// The module's one game.
struct Guest {
    run: GuestRun,
    finished: bool,
    pump: Option<crate::event_loop::GuestPump>,
}

// A WASI module has one thread: `thread_local` is how its non-`Sync` state is
// a static.
thread_local! {
    static GUEST: RefCell<Option<Guest>> = const { RefCell::new(None) };
    static ARGUMENTS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    static STATUS: RefCell<String> = const { RefCell::new(String::new()) };
    static FRAME_BOUNDARY: Cell<bool> = const { Cell::new(false) };
    /// A host-driven fast-forward: how many more frame boundaries to run before handing one back (`0` = hand back each).
    static FAST_SKIP: Cell<u32> = const { Cell::new(0) };
    /// The fast-forward's frames per hand-back, so the skipped ones can be counted again.
    static FAST_EVERY: Cell<u32> = const { Cell::new(0) };
    /// The collector guard needs the VM, which exists from the first step on.
    static ARMED: Cell<bool> = const { Cell::new(false) };
}

/// The Ruby half of the stepping: the game's fiber and the transfers.
const STEPPER: &str = r#"
module Susanoo
  module Guest
    class << self
      # Made at the top level with public visibility: the game's scripts
      # are evaluated from this block, and RGSS1 runs them as `nil.eval`.
      # mkxp-z called that eval from C, so a top-level `def` became a public
      # method of Object; games call such methods with explicit receivers
      # (Infinite Fusion's `GenOneStyle#dispose`). A block written inside
      # this class would put them here instead.
      def start
        @game = TOPLEVEL_BINDING.eval("Fiber.new { public; Susanoo::Guest.__run_scripts }")
        @current = @game
      end

      # One frame: into the game until its next frame boundary. True while
      # the game goes on.
      def step
        @main = Fiber.current
        return false unless @current&.alive?
        @current.transfer
        @game.alive?
      end

      # The frame boundary, from inside the game: back to the host's step.
      def frame
        @current = Fiber.current
        @main.transfer
      end
    end
  end
end
"#;

fn record_failure(message: String) {
    crate::host::log(&format!("guest: {message}"));
    STATUS.with(|status| *status.borrow_mut() = message);
}

fn record_ruby_failure(context: &str, error: magnus::Error) {
    let mut message = format!("{context}: {error}");
    if let Some(exception) = error.value()
        && let Ok(backtrace) = exception.funcall::<_, _, Option<Vec<String>>>("backtrace", ())
        && let Some(backtrace) = backtrace
    {
        for line in backtrace.iter().take(40) {
            message.push_str("\n  ");
            message.push_str(line);
        }
    }
    record_failure(message);
}

fn guest_module(ruby: &Ruby) -> Result<RModule, magnus::Error> {
    ruby.class_object()
        .const_get::<_, RModule>("Susanoo")?
        .const_get::<_, RModule>("Guest")
}

/// `Susanoo::Guest.__stack_pointer`: the guest's C stack pointer, for the
/// tests that prove it does not creep (a fiber switch under a rescue used to
/// lose a few hundred bytes per exception).
fn stack_pointer() -> i64 {
    // SAFETY: CRuby's WASI runtime is linked in.
    unsafe { rb_wasm_get_stack_pointer() as usize as i64 }
}

/// `Susanoo::Guest.__memory_size`: the guest's linear memory in bytes, for the
/// tests that prove the heap does not grow (a VM tag's jump buffer used to
/// leak on every `break` out of a block).
fn memory_size() -> i64 {
    #[cfg(target_arch = "wasm32")]
    {
        (core::arch::wasm32::memory_size(0) * 65536) as i64
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        0
    }
}

/// `Susanoo::Guest.__run_scripts`: the game, on its fiber.
fn run_scripts_entry() {
    // SAFETY: called by Ruby on the VM's (only) thread.
    let ruby = unsafe { Ruby::get_unchecked() };
    let call = GUEST.with(|guest| {
        guest
            .borrow()
            .as_ref()
            .map(|guest| &guest.run.call as *const crate::ruby_host::VmCall)
    });
    let outcome = match call {
        // SAFETY: the call lives in the guest, which lives as long as the
        // module; the game's fiber is its only reader and the cell is not
        // borrowed while the game runs.
        Some(call) => crate::ruby_host::run_scripts(&ruby, unsafe { &*call }),
        None => Err("no game".to_string()),
    };
    if let Err(error) = outcome {
        record_failure(error);
    }
    GUEST.with(|guest| {
        if let Some(guest) = guest.borrow_mut().as_mut() {
            guest.finished = true;
        }
    });
    // The game is over: back to the step that ran it, for good.
    if let Ok(module) = guest_module(&ruby) {
        let _ = module.funcall::<_, _, Value>("frame", ());
    }
}

unsafe extern "C" fn boot_main(_argc: c_int, _argv: *mut *mut c_char) -> c_int {
    let arguments = ARGUMENTS.with(|arguments| arguments.borrow().clone());
    let run = match crate::startup_host::begin_guest(&arguments) {
        Ok(run) => run,
        Err(error) => {
            record_failure(error);
            return 1;
        }
    };
    let defined = (|| -> Result<(), magnus::Error> {
        let ruby = run.vm.ruby();
        ruby.eval::<Value>(STEPPER)?;
        let guest = guest_module(ruby)?;
        guest.define_singleton_method("__run_scripts", function!(run_scripts_entry, 0))?;
        guest.define_singleton_method("__stack_pointer", function!(stack_pointer, 0))?;
        guest.define_singleton_method("__memory_size", function!(memory_size, 0))?;
        guest.funcall::<_, _, Value>("start", ())?;
        Ok(())
    })();
    if let Err(error) = defined {
        record_failure(format!("the stepper: {error}"));
        return 1;
    }
    let pump = crate::event_loop::guest_pump(run.sync, run.event);
    GUEST.with(|guest| {
        *guest.borrow_mut() = Some(Guest {
            run,
            finished: false,
            pump,
        });
    });
    0
}

unsafe extern "C" fn step_main(_argc: c_int, _argv: *mut *mut c_char) -> c_int {
    // A batched step runs several game frames inside one host call, and the collector must not run in that window: the
    // guest's root scan rides on the frame boundary (the Asyncify unwind), so a collection between two boundaries loses
    // live objects and the heap is corrupted later. Measured with the real game: batching with the collector running
    // trapped about two runs in three, with the collector held off, none. It is let go at the hand-back, inside the
    // Asyncify loop (a Ruby call outside it breaks the state machine), so the next allocation may collect as usual.
    let batched = FAST_EVERY.get() > 1;
    let was_enabled = batched && gc_step("disable", true);
    // SAFETY: the VM is up (`boot` succeeded) and this is its thread.
    let ruby = unsafe { Ruby::get_unchecked() };
    let out = match guest_module(&ruby).and_then(|guest| guest.funcall::<_, _, bool>("step", ())) {
        Ok(true) => 1,
        Ok(false) => 0,
        Err(error) => {
            record_ruby_failure("the step", error);
            0
        }
    };
    if was_enabled {
        gc_step("enable", false);
    }
    out
}

/// Called by the frame cycle when a frame is finished: back to the host.
pub(crate) fn frame_boundary() {
    // Startup can ask the frame cycle to show a failure before a VM exists.
    if !GUEST.with(|guest| guest.borrow().is_some()) {
        return;
    }
    // A host-driven fast-forward: the game keeps running inside one host step, and only every `FAST_EVERY`-th frame
    // boundary hands the picture back. The game's own loop, its input and its clock run for every frame — nothing inside
    // the game is skipped; only the host's per-frame work (the fiber switch, the readback, the picture) is thinned out.
    // A host-driven fast-forward: the game keeps running inside one host step, and only every `FAST_EVERY`-th frame
    // boundary hands the picture back. Not used by the shipped host yet: batching costs the guest its memory safety (see
    // `susanoo_guest_fast`).
    let every = FAST_EVERY.get();
    if every > 1 {
        let skip = FAST_SKIP.get();
        if skip > 0 {
            FAST_SKIP.set(skip - 1);
            return;
        }
        FAST_SKIP.set(every - 1);
    }
    // SAFETY: the frame cycle runs on the VM's thread, inside the game's fiber.
    let ruby = unsafe { Ruby::get_unchecked() };
    FRAME_BOUNDARY.set(true);
    let result = guest_module(&ruby).and_then(|guest| guest.funcall::<_, _, Value>("frame", ()));
    FRAME_BOUNDARY.set(false);
    if let Err(error) = result {
        record_ruby_failure("the frame boundary", error);
    }
}

/// The host's events (keys) before a frame, as the native event thread
/// handles them between frames. `false` once the game was asked to end.
fn pump_events() -> bool {
    GUEST.with(|guest| {
        let mut guest = guest.borrow_mut();
        match guest.as_mut().and_then(|guest| guest.pump.as_mut()) {
            Some(pump) => crate::event_loop::guest_drain(pump),
            None => true,
        }
    })
}

// --- the exports -------------------------------------------------------------

/// A buffer of `len` bytes the host writes arguments into.
#[unsafe(no_mangle)]
pub extern "C" fn susanoo_guest_alloc(len: usize) -> *mut u8 {
    let buffer = vec![0u8; len.max(1)].into_boxed_slice();
    Box::into_raw(buffer).cast()
}

/// Frees a buffer from [`susanoo_guest_alloc`].
///
/// # Safety
/// `pointer` and `len` are one allocation's, freed once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn susanoo_guest_free(pointer: *mut u8, len: usize) {
    // SAFETY: the caller's contract.
    drop(unsafe { Box::from_raw(std::ptr::slice_from_raw_parts_mut(pointer, len.max(1))) });
}

/// One argument of the engine's command line, before [`susanoo_guest_boot`].
///
/// # Safety
/// `text` names `len` readable bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn susanoo_guest_argument(text: *const u8, len: usize) {
    // SAFETY: the caller's contract.
    let bytes = unsafe { std::slice::from_raw_parts(text, len) };
    let argument = String::from_utf8_lossy(bytes).into_owned();
    ARGUMENTS.with(|arguments| arguments.borrow_mut().push(argument));
}

/// Installs the application-owned companion preload before boot.
/// # Safety
/// `text` names `len` readable bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn susanoo_guest_preload(text: *const u8, len: usize) -> i32 {
    // SAFETY: the caller's contract.
    let bytes = unsafe { std::slice::from_raw_parts(text, len) };
    let Ok(source) = std::str::from_utf8(bytes) else {
        return 0;
    };
    crate::companion::enable_pokedaisy_preload(source.to_owned());
    1
}

/// Starts the engine and the VM, and prepares the game's fiber. 0 on success.
#[unsafe(no_mangle)]
pub extern "C" fn susanoo_guest_boot() -> c_int {
    crate::engine::install();
    susanoo_core::settings::set_data_dir_override(Some(std::path::PathBuf::from("/data")));
    crate::audio::enable_pull(SAMPLE_RATE);
    crate::audio::install(&susanoo_core::engine::LaunchSettings::default());
    crate::graphics_host::set_external_pacing(true);
    // SAFETY: the reactor's constructors ran; `boot_main` runs inside the loop.
    unsafe { rb_wasm_rt_start(boot_main, 0, std::ptr::null_mut()) }
}

/// One frame of the game. 1 while it goes on, 0 once it ended.
#[unsafe(no_mangle)]
pub extern "C" fn susanoo_guest_step() -> c_int {
    if !ARMED.with(|armed| armed.replace(true)) {
        // SAFETY: the VM is up before the first step (`boot` succeeded).
        unsafe { susanoo_gc_window_arm() };
    }
    // SAFETY: outside every collection, and the state machine is quiescent between steps.
    unsafe { susanoo_gc_window_close() };
    if !pump_events() {
        crate::event_loop::request_termination_now();
    }
    let finished = GUEST.with(|guest| guest.borrow().as_ref().is_none_or(|guest| guest.finished));
    if finished {
        return 0;
    }
    // A batched step runs several game frames before the host takes the picture back, and the collector must not run in
    // that window: the guest's root scan relies on the frame boundary (the Asyncify unwind), so a collection between two
    // boundaries loses live objects and the heap is corrupted later (measured: batching with the collector on trapped
    // about two runs in three; with it off, none). It is held off for the batch and let go at the hand-back, where the
    // next allocation may collect exactly as it does with one frame a step.
    // SAFETY: as in `susanoo_guest_boot`.
    let next = unsafe { rb_wasm_rt_start(step_main, 0, std::ptr::null_mut()) };
    if GUEST.with(|guest| guest.borrow().as_ref().is_some_and(|guest| guest.finished)) {
        return 0;
    }
    next
}

/// A host-driven fast-forward: run [frames_per_step] game frames inside one host step and hand back the last one. The
/// game's loop, its input and its clock run for every frame, so nothing inside the game is skipped. 1 turns it off.
#[unsafe(no_mangle)]
pub extern "C" fn susanoo_guest_fast(frames_per_step: c_int) {
    let every = frames_per_step.max(1) as u32;
    FAST_EVERY.set(every);
    FAST_SKIP.set(every - 1);
    crate::graphics_host::set_fast_forward(0);
}

/// `GC.disable` / `GC.enable`, through magnus (the guest links CRuby, not `rb-sys`): `true` when [expected] matches the
/// answer — `GC.disable` answers whether the collector was already off, so `disable` with `expected = true` means it was
/// on and this call turned it off.
fn gc_step(name: &str, expected: bool) -> bool {
    // SAFETY: the VM is up (the step only runs after a successful boot) and this is its thread.
    let ruby = unsafe { Ruby::get_unchecked() };
    let answer = ruby
        .class_object()
        .const_get::<_, RModule>("GC")
        .and_then(|gc| gc.funcall::<_, _, Value>(name, ()));
    match answer {
        Ok(value) => value.to_bool() == expected,
        Err(_) => false,
    }
}

/// A key the host's pad changed, as the native host posts it.
#[unsafe(no_mangle)]
pub extern "C" fn susanoo_guest_key(scancode: c_int, pressed: c_int) {
    crate::window::post_event(&crate::events::Event::Key {
        scancode,
        pressed: pressed != 0,
        repeat: false,
    });
}

/// Results of [`susanoo_guest_event_v1`]. `EVENT_OK`: the event was queued
/// for the game's next frame.
pub const EVENT_OK: c_int = 0;
/// The message is not a valid version 1 event (`events/codec.rs`).
pub const EVENT_MALFORMED: c_int = -1;
/// The message's version is not 1.
pub const EVENT_UNSUPPORTED_VERSION: c_int = -2;
/// The event cannot be delivered to a guest: a background transition, which
/// would halt the engine's threads, and the guest has no thread to halt.
pub const EVENT_NOT_IN_GUEST: c_int = -3;
/// No game is running (before boot, or after the game ended).
pub const EVENT_NO_GAME: c_int = -4;
/// The export panicked; nothing was queued.
pub const EVENT_PANIC: c_int = -5;

/// One native event, as the host encodes it (`events/codec.rs`, version 1).
///
/// Ingress semantics, the same as [`susanoo_guest_key`]: the host calls this
/// between two [`susanoo_guest_step`] calls, on the thread that owns the
/// module. The event goes into the window queue the engine's loop reads, and
/// the next step's `pump_events` handles it before the frame runs. Nothing
/// here calls Ruby, and nothing here runs a frame.
///
/// # Safety
/// `bytes` names `len` readable bytes (`len` 0 may pass a null pointer).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn susanoo_guest_event_v1(bytes: *const u8, len: usize) -> c_int {
    let message: &[u8] = if len == 0 {
        &[]
    } else if bytes.is_null() {
        return EVENT_MALFORMED;
    } else {
        // SAFETY: the caller's contract.
        unsafe { std::slice::from_raw_parts(bytes, len) }
    };
    std::panic::catch_unwind(|| ingest_event(message)).unwrap_or(EVENT_PANIC)
}

/// The body of [`susanoo_guest_event_v1`].
fn ingest_event(message: &[u8]) -> c_int {
    let running = GUEST.with(|guest| guest.borrow().as_ref().is_some_and(|guest| !guest.finished));
    if !running {
        return EVENT_NO_GAME;
    }
    let decoded = match codec::decode(message) {
        Ok(decoded) => decoded,
        Err(CodecError::UnsupportedVersion(_)) => return EVENT_UNSUPPORTED_VERSION,
        Err(error) => {
            crate::host::log(&format!("guest event: {error}"));
            return EVENT_MALFORMED;
        }
    };
    match decoded.event {
        Event::Background(true) => return EVENT_NOT_IN_GUEST,
        // The key's modifiers are the engine's mask in `event.c`, which the
        // loop reads for the fullscreen toggle; `Event` has no field for them,
        // so the queue entry is built here, as `window.rs` builds the others.
        Event::Key {
            scancode,
            pressed,
            repeat,
        } => {
            let mut key = MkxpzEvent::with(if pressed {
                window::KEY_DOWN
            } else {
                window::KEY_UP
            });
            key.a = scancode;
            key.c = decoded.modifiers as i32;
            key.d = i32::from(repeat);
            window::post(key);
        }
        // The engine's text holds 31 bytes per event: a longer text becomes
        // several events, each a whole character run.
        Event::Text(text) => {
            let limit = MkxpzEvent::default().text.len() - 1;
            for piece in codec::split_text(&text, limit) {
                window::post_event(&Event::Text(piece.to_owned()));
            }
        }
        other => window::post_event(&other),
    }
    EVENT_OK
}

/// Mixes `frames` stereo frames of the game's sound into `out` (f32, L then R).
///
/// # Safety
/// `out` names `frames * 2` writable floats.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn susanoo_guest_audio(out: *mut f32, frames: usize) {
    // SAFETY: the caller's contract.
    let samples = unsafe { std::slice::from_raw_parts_mut(out, frames * 2) };
    crate::audio::pull_stereo(samples);
}

/// True only at a suspended frame without unsnapshotable WASI descriptors.
#[unsafe(no_mangle)]
pub extern "C" fn susanoo_guest_can_snapshot() -> i32 {
    // SAFETY: the WASI guest's descriptor tracker only reads its own state.
    i32::from(FRAME_BOUNDARY.get() && unsafe { susanoo_guest_no_open_files() } != 0)
}

/// The game's frame rate.
#[unsafe(no_mangle)]
pub extern "C" fn susanoo_guest_frame_rate() -> c_int {
    crate::graphics_host::frame_rate()
}

/// The game's screen size, two ints written into `out`.
///
/// # Safety
/// `out` names two writable ints.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn susanoo_guest_screen_size(out: *mut c_int) {
    let [width, height] = crate::graphics_host::screen_size();
    // SAFETY: the caller's contract.
    unsafe {
        *out = width;
        *out.add(1) = height;
    }
}

/// A reset at the game's next frame boundary (F12's path).
#[unsafe(no_mangle)]
pub extern "C" fn susanoo_guest_reset() {
    crate::event_loop::request_reset();
}

/// The last failure as UTF-8 (`susanoo_guest_status_len` bytes), empty when none.
#[unsafe(no_mangle)]
pub extern "C" fn susanoo_guest_status_ptr() -> *const u8 {
    STATUS.with(|status| status.borrow().as_ptr())
}

/// The length of [`susanoo_guest_status_ptr`].
#[unsafe(no_mangle)]
pub extern "C" fn susanoo_guest_status_len() -> usize {
    STATUS.with(|status| status.borrow().len())
}
