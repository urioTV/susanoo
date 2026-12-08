//! The libretro core's quick save: the game's Ruby-level state, taken and
//! restored at a frame boundary by the game's own thread.
//!
//! A frontend's `retro_serialize` runs on the frontend's thread, never on the
//! game's: calling Ruby from it would cross a Rust frame with a `longjmp` under
//! it (`docs/rust-engine.md`, rules 1 and 2). So the core leaves a *request*
//! here, and the game's own Ruby serves it from the `Graphics.update` hook in
//! `quicksave.rb` — a frame boundary, with no Rust frame of the engine's on the
//! stack, and only while the game is on the field. The core waits for the
//! answer and never calls Ruby itself.
//!
//! The Ruby side is the game's state: every `$game_*` global plus the known
//! Essentials ones, as one Marshal payload (see `quicksave.rb`). The core wraps
//! that payload in its own container with a game fingerprint
//! (`susanoo-libretro`'s `state.rs`), so a state from another game is refused.
//!
//! Nothing is installed unless a host asked for it ([`enable`]), which only the
//! libretro core does: the Android application and the desktop harness keep
//! their own save systems and no extra hook.
//!
//! ```ruby
//! SusanooState.request   # => 0 none, 1 capture, 2 restore
//! SusanooState.payload   # => String (the state to restore, binary)
//! SusanooState.deliver(bytes, skipped)  # => true
//! SusanooState.restored  # => true
//! SusanooState.fail(code, message)      # => true
//! ```

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use magnus::{Module, RModule, RString, Ruby, Value};

/// The script the VM evaluates once, after the game's own classes are defined.
const SCRIPT: &str = include_str!("quicksave.rb");

/// `SusanooState.request`: nothing to do.
pub const NONE: i64 = 0;
/// `SusanooState.request`: capture the game's state and [`deliver`] it.
pub const CAPTURE: i64 = 1;
/// `SusanooState.request`: restore [`payload`](Payload) (answered with
/// `SusanooState.restored`).
pub const RESTORE: i64 = 2;

/// The game is not on the field (a battle, a message, a menu, an event, a
/// transition): the state may not be taken or restored now.
pub const NOT_SAFE: i32 = 10;
/// The game has no RGSS state to save (`$game_map` and friends are missing).
pub const NO_STATE: i32 = 11;
/// The capture failed (Marshal raised): no state was produced.
pub const CAPTURE_FAILED: i32 = 12;
/// The state could not be read or applied: nothing (or nothing more) was
/// changed.
pub const RESTORE_FAILED: i32 = 13;
/// There is no game to take a state of, or the quick save is not installed.
pub const NOT_READY: i32 = 14;
/// A request is still pending: one at a time.
pub const BUSY: i32 = 15;
/// The game did not reach a frame boundary in time; the request is dropped.
pub const TIMEOUT: i32 = 16;
/// The payload is larger than the core's container allows (the core's own
/// check, `susanoo-libretro`'s `state.rs`).
pub const TOO_LARGE: i32 = 17;

/// Whether a host asked for the quick save. Only the libretro core does.
static ENABLED: AtomicBool = AtomicBool::new(false);

/// What the game's Ruby is asked for: a capture, or a restore of `payload`.
enum Kind {
    Capture,
    Restore(Vec<u8>),
}

struct Request {
    id: u64,
    kind: Kind,
}

/// The answer the game's Ruby gave for one request.
struct Reply {
    id: u64,
    /// The capture's payload, or empty for a restore.
    payload: Vec<u8>,
    /// The globals the game left out of the capture (a log line, never fatal).
    skipped: Vec<String>,
    result: Result<(), Failure>,
}

/// The transport between the two threads. One request and one answer at a time;
/// nothing grows.
struct Slot {
    next_id: u64,
    request: Option<Request>,
    /// The request the game's Ruby has taken and not answered yet.
    active: Option<u64>,
    /// The state a restore request carries, until the answer is recorded.
    payload: Option<Vec<u8>>,
    reply: Option<Reply>,
    /// The run is over: a waiting caller is answered instead of waiting for a
    /// game that will never reach a frame.
    closed: bool,
}

static SLOT: Mutex<Slot> = Mutex::new(Slot {
    next_id: 1,
    request: None,
    active: None,
    payload: None,
    reply: None,
    closed: false,
});

static WAKE: Condvar = Condvar::new();

fn slot() -> MutexGuard<'static, Slot> {
    SLOT.lock().unwrap_or_else(|poison| poison.into_inner())
}

/// A request the game refused or could not serve, with the code the core logs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failure {
    pub code: i32,
    pub message: String,
}

impl Failure {
    fn new(code: i32, message: impl Into<String>) -> Failure {
        Failure {
            code,
            message: message.into(),
        }
    }
}

/// A captured state: the Ruby payload and the globals the game left out.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Captured {
    pub payload: Vec<u8>,
    pub skipped: Vec<String>,
}

/// Enables the quick save for the next VM (before it starts). Idempotent; the
/// transport is cleared, so nothing from an earlier run can answer.
pub fn enable() {
    // Nothing from an earlier run may answer, and the run about to start is
    // open for requests (`clear` closes it).
    clear();
    let mut slot = slot();
    slot.closed = false;
    ENABLED.store(true, Ordering::SeqCst);
    WAKE.notify_all();
}

/// Whether a host asked for the quick save.
pub fn enabled() -> bool {
    ENABLED.load(Ordering::SeqCst)
}

/// Forgets every request and answer and releases a waiting caller: the run they
/// belong to is over.
pub fn clear() {
    let mut slot = slot();
    slot.request = None;
    slot.active = None;
    slot.payload = None;
    slot.reply = None;
    slot.closed = true;
    WAKE.notify_all();
}

/// The process-wide transport is used by one game's VM and one frontend: a
/// second request while one waits is [`BUSY`], never a second pending pick.
///
/// `timeout` bounds the wait for the game's next frame boundary. On
/// [`TIMEOUT`] the request is dropped unless the game already took it; a later
/// answer to a dropped request is discarded.
pub fn capture(timeout: Duration) -> Result<Captured, Failure> {
    let (payload, skipped) = wait(Kind::Capture, timeout)?;
    Ok(Captured {
        payload,
        skipped: skipped
            .split_whitespace()
            .map(str::to_string)
            .collect::<Vec<_>>(),
    })
}

/// Restores `payload` (the bytes [`capture`] produced) at the game's next safe
/// frame boundary. Nothing is changed when the game is not on the field.
pub fn restore(payload: &[u8], timeout: Duration) -> Result<(), Failure> {
    wait(Kind::Restore(payload.to_vec()), timeout).map(|_| ())
}

/// Leaves the request for the game's Ruby, waits for its answer, and takes it.
fn wait(kind: Kind, timeout: Duration) -> Result<(Vec<u8>, String), Failure> {
    if !enabled() {
        return Err(Failure::new(
            NOT_READY,
            "the quick save is not enabled in this run",
        ));
    }
    let mut slot = slot();
    if slot.closed {
        return Err(Failure::new(NOT_READY, "no game is running"));
    }
    if slot.request.is_some() || slot.active.is_some() {
        return Err(Failure::new(BUSY, "another request is still pending"));
    }
    let id = slot.next_id;
    slot.next_id += 1;
    slot.request = Some(Request { id, kind });
    WAKE.notify_all();
    let deadline = Instant::now() + timeout;
    loop {
        if slot.closed {
            slot.request = None;
            slot.active = None;
            slot.payload = None;
            return Err(Failure::new(NOT_READY, "the game ended first"));
        }
        // An answer to a request that was already given up on is discarded.
        if let Some(reply) = slot.reply.take()
            && reply.id == id
        {
            return match reply.result {
                Ok(()) => Ok((reply.payload, reply.skipped.join(" "))),
                Err(failure) => Err(failure),
            };
        }
        let now = Instant::now();
        if now >= deadline {
            if slot
                .request
                .as_ref()
                .is_some_and(|request| request.id == id)
            {
                slot.request = None;
            }
            return Err(Failure::new(
                TIMEOUT,
                format!("the game did not reach a frame in {timeout:?}"),
            ));
        }
        slot = WAKE
            .wait_timeout(slot, deadline - now)
            .unwrap_or_else(|poison| poison.into_inner())
            .0;
    }
}

/// Defines `SusanooState` and evaluates the hook, once per VM, before the game's
/// scripts. A run that did not [`enable`] the quick save installs nothing.
pub fn install(ruby: &Ruby) -> Result<(), String> {
    if !enabled() {
        return Ok(());
    }
    let module = ruby
        .define_module("SusanooState")
        .map_err(|error| format!("the SusanooState module: {error}"))?;
    module
        .define_module_function("request", magnus::function!(request, 0))
        .and_then(|_| module.define_module_function("payload", magnus::function!(payload, 0)))
        .and_then(|_| module.define_module_function("deliver", magnus::function!(deliver, 2)))
        .and_then(|_| module.define_module_function("restored", magnus::function!(restored, 0)))
        .and_then(|_| module.define_module_function("fail", magnus::function!(fail, 2)))
        .map_err(|error| format!("the SusanooState functions: {error}"))?;
    // The codes the script compares against, so both sides read one table.
    define_code(module, "NONE", NONE)?;
    define_code(module, "CAPTURE", CAPTURE)?;
    define_code(module, "RESTORE", RESTORE)?;
    define_code(module, "NOT_SAFE", i64::from(NOT_SAFE))?;
    define_code(module, "NO_STATE", i64::from(NO_STATE))?;
    define_code(module, "CAPTURE_FAILED", i64::from(CAPTURE_FAILED))?;
    define_code(module, "RESTORE_FAILED", i64::from(RESTORE_FAILED))?;
    ruby.eval::<Value>(SCRIPT)
        .map(|_| {
            crate::host::log("quicksave: the quick save is installed");
        })
        .map_err(|error| format!("the quick save script: {error}"))
}

fn define_code(module: RModule, name: &str, value: i64) -> Result<(), String> {
    module
        .const_set(name, value)
        .map_err(|error| format!("SusanooState::{name}: {error}"))
}

/// `SusanooState.request`: takes the pending request, if any. The answer must
/// follow (`deliver`, `restored` or `fail`), or the next request is refused as
/// [`BUSY`].
fn request(_ruby: &Ruby) -> i64 {
    let mut slot = slot();
    let Some(request) = slot.request.take() else {
        return NONE;
    };
    slot.active = Some(request.id);
    match request.kind {
        Kind::Capture => CAPTURE,
        Kind::Restore(payload) => {
            slot.payload = Some(payload);
            RESTORE
        }
    }
}

/// `SusanooState.payload`: the state a restore request carries, as a binary
/// String (empty when there is none).
fn payload(ruby: &Ruby) -> RString {
    let bytes = slot().payload.clone().unwrap_or_default();
    ruby.str_from_slice(&bytes)
}

/// `SusanooState.deliver(bytes, skipped)`: the captured state, and the globals
/// the game left out as one space-separated String. `true` when there was a
/// capture waiting for it.
fn deliver(bytes: RString, skipped: Value) -> bool {
    // SAFETY: the bytes are copied out at once, on the game thread that owns the
    // string; nothing runs Ruby code between this read and the copy.
    let payload = unsafe { bytes.as_slice() }.to_vec();
    let skipped = RString::from_value(skipped)
        .and_then(|text| text.to_string().ok())
        .unwrap_or_default();
    answer(Reply {
        id: 0,
        payload,
        skipped: skipped.split_whitespace().map(str::to_string).collect(),
        result: Ok(()),
    })
}

/// `SusanooState.restored`: a restore request was applied.
fn restored() -> bool {
    answer(Reply {
        id: 0,
        payload: Vec::new(),
        skipped: Vec::new(),
        result: Ok(()),
    })
}

/// `SusanooState.fail(code, message)`: the request could not be served. The code
/// is one of this module's, the message the log line.
fn fail(code: i64, message: Value) -> bool {
    let message = RString::from_value(message)
        .and_then(|text| text.to_string().ok())
        .unwrap_or_else(|| "no reason given".to_string());
    answer(Reply {
        id: 0,
        payload: Vec::new(),
        skipped: Vec::new(),
        result: Err(Failure::new(code as i32, message)),
    })
}

/// Records the answer to the active request and wakes the caller.
fn answer(mut reply: Reply) -> bool {
    let mut slot = slot();
    let Some(id) = slot.active.take() else {
        return false;
    };
    reply.id = id;
    slot.payload = None;
    slot.reply = Some(reply);
    WAKE.notify_all();
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The transport is process-wide: these tests take turns, and each leaves it
    /// as `enable` does.
    static TURNS: Mutex<()> = Mutex::new(());

    fn turn() -> MutexGuard<'static, ()> {
        let turn = TURNS.lock().unwrap_or_else(|poison| poison.into_inner());
        enable();
        turn
    }

    /// A capture is left for the game, and its answer comes back to the caller:
    /// the whole path the core uses, with this thread playing the game.
    #[test]
    fn a_capture_waits_for_the_game_and_answers_its_payload() {
        let _turn = turn();
        let captured = std::thread::scope(|scope| {
            let waiter = scope.spawn(|| capture(Duration::from_secs(5)));
            // The game's side: the request, then the answer.
            let kind = loop {
                let kind = request_without_ruby();
                if kind != NONE {
                    break kind;
                }
                std::thread::yield_now();
            };
            assert_eq!(kind, CAPTURE);
            assert!(deliver_without_ruby(b"state", ""));
            waiter.join().unwrap()
        });
        let captured = captured.expect("the answer arrives");
        assert_eq!(captured.payload, b"state");
        assert!(captured.skipped.is_empty());
    }

    /// A game that is not on the field refuses the request with its code, and
    /// nothing is left pending.
    #[test]
    fn a_refusal_reaches_the_caller_with_the_games_code() {
        let _turn = turn();
        let refused = std::thread::scope(|scope| {
            let waiter = scope.spawn(|| restore(b"state", Duration::from_secs(5)));
            while request_without_ruby() == NONE {
                std::thread::yield_now();
            }
            assert_eq!(
                slot().payload.as_deref(),
                Some(&b"state"[..]),
                "the game is handed the state it would restore"
            );
            assert!(fail_without_ruby(i64::from(NOT_SAFE), "not on the field"));
            waiter.join().unwrap()
        });
        assert_eq!(
            refused,
            Err(Failure::new(NOT_SAFE, "not on the field")),
            "the game's code and reason"
        );
    }

    /// A request nobody answers is given up on after the timeout, and the next
    /// one is not blocked by it.
    #[test]
    fn a_request_with_no_answer_times_out_and_unblocks_the_next_one() {
        let _turn = turn();
        let failure = capture(Duration::from_millis(10)).expect_err("no game answers");
        assert_eq!(failure.code, TIMEOUT);
        assert!(capture(Duration::from_millis(10)).is_err(), "still nothing");
        clear();
        assert_eq!(
            capture(Duration::from_secs(1)).expect_err("no game").code,
            NOT_READY
        );
    }

    /// Nothing is installed unless a host asked for it.
    #[test]
    fn the_quick_save_is_off_until_a_host_enables_it() {
        let _turn = turn();
        ENABLED.store(false, Ordering::SeqCst);
        clear();
        assert!(!enabled());
        assert_eq!(
            capture(Duration::from_millis(1)).expect_err("off").code,
            NOT_READY
        );
    }

    /// The Ruby module's own functions, without a VM: `request`, `deliver` and
    /// `fail` are plain Rust, so the transport can be checked without Ruby.
    fn request_without_ruby() -> i64 {
        let mut slot = slot();
        let Some(request) = slot.request.take() else {
            return NONE;
        };
        slot.active = Some(request.id);
        match request.kind {
            Kind::Capture => CAPTURE,
            Kind::Restore(payload) => {
                slot.payload = Some(payload);
                RESTORE
            }
        }
    }

    fn deliver_without_ruby(bytes: &[u8], skipped: &str) -> bool {
        answer(Reply {
            id: 0,
            payload: bytes.to_vec(),
            skipped: skipped.split_whitespace().map(str::to_string).collect(),
            result: Ok(()),
        })
    }

    fn fail_without_ruby(code: i64, message: &str) -> bool {
        answer(Reply {
            id: 0,
            payload: Vec::new(),
            skipped: Vec::new(),
            result: Err(Failure::new(code as i32, message)),
        })
    }
}
