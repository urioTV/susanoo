//! The request side of `SusanooCompanionChannel`, in a real VM: the preload's
//! Ruby takes a request and answers it, and the host's C-ABI sees nothing but the
//! game's own code.
//!
//! One VM per process, so this file holds one test (as `companion_channel_vm.rs`).

use susanoo::companion;
use susanoo::companion::abi::{
    BAD_CODE, REQUEST_ACCEPTED, REQUEST_ANSWERED, REQUEST_BUSY, REQUEST_FLY, REQUEST_HEAL,
    REQUEST_MAX, REQUEST_NO_GAME, REQUEST_PC, REQUEST_PENDING, REQUEST_SAVE, REQUEST_UNKNOWN,
    REQUEST_WILD, susanoo_companion_request, susanoo_companion_request_result,
};
use susanoo::companion::request::{FAILED, OK, UNSUPPORTED};
use susanoo_ruby::vm::{Options, Vm};

/// A stand-in for the app's preload: it defines a probe and nothing else, so the
/// test drives the channel's own calls in the order a real preload would call
/// them from its `Graphics.update` hook.
const PRELOAD: &str = r#"
module RequestProbe
  RESULTS = {}
end
RequestProbe::RESULTS[:protocol] = SusanooCompanionChannel.protocol
"#;

/// Queues a SAVE through the C ABI; the code and the id it wrote.
fn request_save() -> (i32, u64) {
    request_kind(REQUEST_SAVE)
}

/// Queues `kind` (with argument 0) through the C ABI; the code and the id it
/// wrote.
fn request_kind(kind: u32) -> (i32, u64) {
    request_with(kind, 0)
}

/// Queues `kind` with `arg` through the C ABI; the code and the id it wrote.
fn request_with(kind: u32, arg: i32) -> (i32, u64) {
    let mut id = 0u64;
    // SAFETY: `id` is a valid local for the call.
    let code = unsafe { susanoo_companion_request(kind, arg, &mut id) };
    (code, id)
}

/// A request's state through the C ABI; the code and the answer it wrote.
fn request_result(id: u64) -> (i32, i32) {
    let mut code = i32::MIN;
    // SAFETY: `code` is a valid local for the call.
    let report = unsafe { susanoo_companion_request_result(id, &mut code) };
    (report, code)
}

#[test]
fn the_preload_takes_a_request_and_answers_it_with_the_games_code() {
    companion::enable_pokedaisy_preload(PRELOAD.to_string());
    let vm = Vm::start(&Options::default()).expect("the VM starts");
    let ruby = vm.ruby();
    companion::install(ruby).expect("the opted-in install");

    let protocol: i64 = ruby
        .eval("RequestProbe::RESULTS[:protocol]")
        .expect("protocol");
    assert_eq!(protocol, 1, "the protocol stays 1");

    // Before the preload took a request, the host is told the game has none.
    assert_eq!(request_save(), (REQUEST_NO_GAME, 0));

    // The frame hook calls `take_request` even when nothing is queued: nil, no
    // exception, and the run counts as having a taker from then on.
    let nothing: bool = ruby
        .eval("SusanooCompanionChannel.take_request.nil?")
        .expect("take with nothing queued");
    assert!(nothing, "nil, not [] and not a raise");
    let (code, id) = request_save();
    assert_eq!(code, REQUEST_ACCEPTED);
    assert_ne!(id, 0, "an accepted request has an id");
    assert_eq!(request_result(id), (REQUEST_PENDING, i32::MIN));
    assert_eq!(request_save(), (REQUEST_BUSY, 0), "one at a time");

    // The game takes it: an Array of three typed values, once.
    let shape: String = ruby
        .eval(&format!(
            r#"
            request = SusanooCompanionChannel.take_request
            again = SusanooCompanionChannel.take_request
            [
              request.class, request.size, request[0], request[1], request[2],
              request[0].equal?({id}), again.inspect,
            ].join(" ")
            "#
        ))
        .expect("take");
    assert_eq!(
        shape,
        format!("Array 3 {id} 1 0 true nil"),
        "take_request is [id, request, arg] and is taken once"
    );
    assert_eq!(
        request_result(id),
        (REQUEST_PENDING, i32::MIN),
        "taken is not answered"
    );

    // The answer is the game's own code, once, by the id the host was given.
    let answered: String = ruby
        .eval(&format!(
            r#"
            [
              SusanooCompanionChannel.answer_request({id}, -2),
              SusanooCompanionChannel.answer_request({id}, -2),
              SusanooCompanionChannel.answer_request({}, 0),
              SusanooCompanionChannel.answer_request({id}, -4),
              SusanooCompanionChannel.answer_request({id}, "ok"),
            ].join(" ")
            "#,
            id + 1
        ))
        .expect("answer");
    assert_eq!(
        answered, "true false false false false",
        "answered once; a stale id, the core's own -4 and a non-Integer are refused"
    );
    assert_eq!(request_result(id), (REQUEST_ANSWERED, UNSUPPORTED));

    // Answered: the next request is accepted, and the old id is unknown.
    let (code, next) = request_save();
    assert_eq!(code, REQUEST_ACCEPTED);
    assert!(next > id, "ids count up");
    assert_eq!(request_result(id), (REQUEST_UNKNOWN, i32::MIN));
    let taken: String = ruby
        .eval(&format!(
            "SusanooCompanionChannel.take_request[0].to_s == \"{next}\" ? \"yes\" : \"wrong\""
        ))
        .expect("take");
    assert_eq!(taken, "yes", "the Ruby side took the id the host queued");
    assert!(
        ruby.eval::<bool>(&format!(
            "SusanooCompanionChannel.answer_request({next}, 0)"
        ))
        .expect("answer")
    );
    assert_eq!(request_result(next), (REQUEST_ANSWERED, OK));

    // A new run: the preload has to register a taker again, and the last run's id
    // names nothing even after a new one is queued.
    companion::clear();
    assert_eq!(request_result(next), (REQUEST_UNKNOWN, i32::MIN));
    assert_eq!(request_save(), (REQUEST_NO_GAME, 0));
    let nothing: bool = ruby
        .eval("SusanooCompanionChannel.take_request.nil?")
        .expect("take after a new run");
    assert!(nothing);
    let (code, last) = request_save();
    assert_eq!(code, REQUEST_ACCEPTED);
    assert!(last > next);
    assert!(
        ruby.eval::<bool>(&format!(
            "SusanooCompanionChannel.answer_request({last}, 0)"
        ))
        .expect("answer")
    );

    // HEAL and PC cross the same Ruby side as SAVE: the code and its argument
    // arrive unchanged in `[id, request, arg]`, and the game's answer is reported
    // verbatim. The core never interprets either code, and any code in range is
    // carried the same way, so a host's new field action needs no core release.
    assert_eq!((REQUEST_HEAL, REQUEST_PC), (2, 3));
    assert_eq!(REQUEST_MAX, 1023);
    for (kind, arg, code) in [
        (REQUEST_HEAL, 0, 2),
        (REQUEST_PC, 0, 3),
        (REQUEST_FLY, 12, 4),
        (REQUEST_WILD, 1, 9),
        (REQUEST_MAX, 0, 1023),
        (500, -7, 500),
    ] {
        let (queued, id) = request_with(kind, arg);
        assert_eq!(queued, REQUEST_ACCEPTED, "kind {code} queued");
        let taken: String = ruby
            .eval(
                r#"
                request = SusanooCompanionChannel.take_request
                [request[0], request[1], request[2]].join(" ")
                "#,
            )
            .expect("take");
        assert_eq!(
            taken,
            format!("{id} {code} {arg}"),
            "the code and its argument cross verbatim"
        );
        assert!(
            ruby.eval::<bool>(&format!("SusanooCompanionChannel.answer_request({id}, -3)"))
                .expect("answer")
        );
        assert_eq!(request_result(id), (REQUEST_ANSWERED, FAILED));
    }

    // 0 and anything above the maximum are outside the protocol: refused before
    // anything is queued, and before the taker is consulted.
    for outside in [0u32, REQUEST_MAX + 1, u32::MAX] {
        assert_eq!(
            request_with(outside, 0),
            (BAD_CODE, 0),
            "code {outside} is outside 1..=REQUEST_MAX"
        );
    }
}
