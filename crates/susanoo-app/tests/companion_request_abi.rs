//! The companion channel's request C-ABI (`companion/abi.rs`,
//! `susanoo_companion_request` / `susanoo_companion_request_result`), against the
//! process-wide channel. The channel is one global, so this file holds one test
//! and runs its steps in order — in its own process, as each integration test
//! binary is, so it starts from a fresh channel. `companion_abi.rs` covers the
//! read/submit side the same way.
//!
//! The game side here is the Rust channel the Ruby glue calls
//! (`SusanooCompanionChannel.take_request` / `answer_request`); the Ruby calls
//! themselves are in `companion_request_vm.rs`.

use std::time::Instant;

use susanoo::companion::abi::{
    BAD_ARGUMENT, BAD_CODE, PANIC, REQUEST_ACCEPTED, REQUEST_ANSWERED, REQUEST_BUSY,
    REQUEST_NO_GAME, REQUEST_PENDING, REQUEST_SAVE, REQUEST_UNKNOWN, susanoo_companion_protocol,
    susanoo_companion_request, susanoo_companion_request_result,
};
use susanoo::companion::channel;
use susanoo::companion::request::{EXPIRED, FAILED, NOT_NOW, OK, REQUEST_TTL, UNSUPPORTED};

/// Queues a SAVE through the C ABI; the code and the id it wrote.
fn request() -> (i32, u64) {
    let mut id = 0u64;
    // SAFETY: `id` is a valid local for the call.
    let code = unsafe { susanoo_companion_request(REQUEST_SAVE, 0, &mut id) };
    (code, id)
}

/// Reads a request's state through the C ABI; the code and the answer it wrote.
fn result(id: u64) -> (i32, i32) {
    let mut code = i32::MIN;
    // SAFETY: `code` is a valid local for the call.
    let report = unsafe { susanoo_companion_request_result(id, &mut code) };
    (report, code)
}

#[test]
fn the_c_abi_queues_one_request_and_reports_the_games_answer() {
    assert_eq!(susanoo_companion_protocol(), channel::PROTOCOL, "unchanged");
    assert_eq!(REQUEST_SAVE, 1);
    assert_eq!(
        (REQUEST_BUSY, REQUEST_UNKNOWN, REQUEST_NO_GAME),
        (-40, -41, -42)
    );
    assert_eq!((REQUEST_PENDING, REQUEST_ANSWERED), (1, 0));
    assert_eq!(
        (OK, NOT_NOW, UNSUPPORTED, FAILED, EXPIRED),
        (0, -1, -2, -3, -4)
    );

    // Arguments are refused before anything is queued or written.
    // SAFETY: a null id is what this checks; it is refused before any write.
    let code = unsafe { susanoo_companion_request(REQUEST_SAVE, 0, std::ptr::null_mut()) };
    assert_eq!(code, BAD_ARGUMENT);
    let mut id = 7u64;
    // SAFETY: `id` is a valid local; the request code is the unknown one.
    let code = unsafe { susanoo_companion_request(9, 0, &mut id) };
    assert_eq!((code, id), (BAD_CODE, 7), "an unknown code writes nothing");
    // SAFETY: a null answer pointer is what this checks.
    let code = unsafe { susanoo_companion_request_result(1, std::ptr::null_mut()) };
    assert_eq!(code, BAD_ARGUMENT);

    // No request has ever been taken: the preload has no request support.
    let untouched = result(1);
    assert_eq!(untouched, (REQUEST_UNKNOWN, i32::MIN), "nothing to report");
    assert_eq!(request(), (REQUEST_NO_GAME, 0));

    // The game takes one (its preload calls take_request every frame, even with
    // nothing queued): from now on the host may ask.
    assert_eq!(
        channel::shared().take_request(Instant::now()),
        None,
        "nothing was queued"
    );
    let (code, first) = request();
    assert_eq!(code, REQUEST_ACCEPTED);
    assert_ne!(first, 0, "an accepted request always has an id");
    assert_eq!(result(first), (REQUEST_PENDING, i32::MIN));
    assert_eq!(result(first + 999), (REQUEST_UNKNOWN, i32::MIN));

    // One at a time: queued or taken, unanswered, is busy.
    assert_eq!(request(), (REQUEST_BUSY, 0));

    // Taken by the game: still pending, still busy.
    let taken = channel::shared().take_request(Instant::now());
    assert_eq!(taken.map(|pending| pending.id), Some(first));
    assert_eq!(result(first), (REQUEST_PENDING, i32::MIN));
    assert_eq!(request(), (REQUEST_BUSY, 0));

    // The game answers with its own code; the answer is repeated verbatim.
    assert!(channel::shared().answer_request(first, UNSUPPORTED, Instant::now()));
    assert_eq!(result(first), (REQUEST_ANSWERED, UNSUPPORTED));
    assert_eq!(result(first), (REQUEST_ANSWERED, UNSUPPORTED));

    // Answered: the next request is accepted, with a fresh id, and the old one
    // becomes unknown.
    let (code, second) = request();
    assert_eq!(code, REQUEST_ACCEPTED);
    assert!(second > first, "ids count up");
    assert_eq!(result(first), (REQUEST_UNKNOWN, i32::MIN));
    channel::shared().take_request(Instant::now());
    // The core's own code is not the game's to give.
    assert!(!channel::shared().answer_request(second, EXPIRED, Instant::now()));
    assert!(channel::shared().answer_request(second, FAILED, Instant::now()));
    assert_eq!(result(second), (REQUEST_ANSWERED, FAILED));

    // A request nobody takes expires with the core's own code, ten seconds in.
    let (code, third) = request();
    assert_eq!(code, REQUEST_ACCEPTED);
    let late = Instant::now() + REQUEST_TTL;
    assert_eq!(
        channel::shared().request_result(third, late),
        susanoo::companion::request::Status::Answered(EXPIRED)
    );
    assert_eq!(result(third), (REQUEST_ANSWERED, EXPIRED));
    assert_eq!(request(), (REQUEST_ACCEPTED, third + 1), "expiry frees it");

    // A new run forgets the request; ids still count, so nothing is mistaken for
    // it, and the taker has to register again.
    channel::shared().clear();
    assert_eq!(result(third + 1), (REQUEST_UNKNOWN, i32::MIN));
    assert_eq!(request(), (REQUEST_NO_GAME, 0));
    assert_eq!(
        channel::shared().take_request(Instant::now()),
        None,
        "the taker is per run"
    );
    let (code, fourth) = request();
    assert_eq!(code, REQUEST_ACCEPTED);
    assert_eq!(fourth, third + 2, "a fresh id, not the last run's");

    // A panic inside a body would come back as PANIC, never as an unwind; the
    // bodies above do not panic, so this only pins the constant the header names.
    assert_eq!(PANIC, -100);
}
