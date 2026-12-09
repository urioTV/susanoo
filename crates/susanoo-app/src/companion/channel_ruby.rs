//! The game's side of the PokeDaisy channel: the `SusanooCompanionChannel`
//! module the trusted preload calls on the game thread.
//!
//! Every method here is an ordinary Ruby call made by the preload inside
//! `Graphics.update`, so it runs on the game thread, inside a magnus call — a
//! Ruby exception can never cross a Rust frame from here. The methods take typed
//! arguments and return Ruby values built here; none of them evaluates a string,
//! and none calls back into the game.
//!
//! ```ruby
//! SusanooCompanionChannel.protocol          # => 1
//! SusanooCompanionChannel.publish(json, 1, frame, battle_id, menu, battler, menu_id)
//! #   => true / false
//! SusanooCompanionChannel.take_action(frame, battle_id, menu, battler, menu_id)
//! #   => {kind: :fight, index: 2} or nil
//! SusanooCompanionChannel.take_request      # => [id, request, arg] or nil
//! SusanooCompanionChannel.answer_request(id, code)  # => true / false
//! ```
//!
//! `battle_id`, `battler` and `menu_id` are Integers or nil; `menu` is a String
//! or nil. `menu_id` is the game's menu entry counter (see `channel.rs`).
//! `take_request` and `answer_request` are the game's side of the host's requests
//! (`request.rs`): a request is taken once, its `request` is a protocol code (1
//! SAVE, 2 HEAL, 3 PC, `request::*`), and its answer is the game's own code.

use magnus::value::ReprValue;
use magnus::{Error, RHash, RString, Ruby, Value};

use super::channel::{self, Action, Observation, PROTOCOL};

/// Defines `SusanooCompanionChannel`. Called once per VM, before the game's
/// scripts, and only when the app opted in (`companion::install`).
pub fn define(ruby: &Ruby) -> Result<(), Error> {
    let module = ruby.define_module("SusanooCompanionChannel")?;
    module.define_module_function("protocol", magnus::function!(protocol, 0))?;
    module.define_module_function("publish", magnus::function!(publish, 7))?;
    module.define_module_function("take_action", magnus::function!(take_action, 5))?;
    module.define_module_function("take_request", magnus::function!(take_request, 0))?;
    module.define_module_function("answer_request", magnus::function!(answer_request, 2))?;
    Ok(())
}

/// The protocol version the preload must agree with before it uses the channel.
fn protocol(_ruby: &Ruby) -> i64 {
    i64::from(PROTOCOL)
}

/// `publish(json, protocol, frame, battle_id, menu, battler, menu_id)`: stores
/// the snapshot under the current menu incarnation. `true` when stored; `false`
/// when refused (the game is never raised at).
fn publish(
    json: RString,
    protocol: i64,
    frame: i64,
    battle_id: Value,
    menu: Value,
    battler: Value,
    menu_id: Value,
) -> Result<bool, Error> {
    // Refused before the copy: a runaway string must not be copied in full first.
    if json.len() > channel::MAX_SNAPSHOT_BYTES {
        return Ok(false);
    }
    // SAFETY: the bytes are copied out at once, on the game thread that owns
    // the string; nothing runs Ruby code between this read and the copy.
    let bytes = unsafe { json.as_slice() }.to_vec();
    let Ok(frame) = u64::try_from(frame) else {
        return Ok(false);
    };
    let observation = observation(battle_id, menu, battler, menu_id)?;
    #[cfg(target_os = "wasi")]
    let stored = super::guest::publish(protocol, &bytes, frame, observation);
    #[cfg(not(target_os = "wasi"))]
    let stored = channel::shared()
        .publish(
            protocol,
            &bytes,
            frame,
            observation,
            std::time::Instant::now(),
        )
        .is_ok();
    Ok(stored)
}

/// `take_action(frame, battle_id, menu, battler, menu_id)`: the pick the game may
/// use now, as `{kind: :fight, index: 2}`, or nil. Taking it forgets it.
fn take_action(
    ruby: &Ruby,
    frame: i64,
    battle_id: Value,
    menu: Value,
    battler: Value,
    menu_id: Value,
) -> Result<Value, Error> {
    let frame = u64::try_from(frame).unwrap_or(0);
    let observation = observation(battle_id, menu, battler, menu_id)?;
    #[cfg(target_os = "wasi")]
    let taken = super::guest::take(frame, observation);
    #[cfg(not(target_os = "wasi"))]
    let taken = channel::shared().take(frame, observation);
    match taken {
        Some(action) => action_hash(ruby, action).map(|hash| hash.as_value()),
        None => Ok(ruby.qnil().as_value()),
    }
}

/// `take_request`: the request the host queued, as `[id, request, arg]`, or nil
/// when there is none. `request` is the protocol code (1 SAVE, 2 HEAL, 3 PC) and
/// `arg` is its reserved argument (0 today). Taking it forgets it; the game answers
/// it by its id. Every call — taken or not — registers this run as having a request
/// taker, which is what lets the host queue one (`request.rs`).
fn take_request(ruby: &Ruby) -> Result<Value, Error> {
    // The lock is released before the Array is built: no Ruby runs with it held.
    #[cfg(target_os = "wasi")]
    let taken = super::guest::take_request();
    #[cfg(not(target_os = "wasi"))]
    let taken = channel::shared().take_request(std::time::Instant::now());
    let Some(pending) = taken else {
        return Ok(ruby.qnil().as_value());
    };
    let array = ruby.ary_new_capa(3);
    array.push(pending.id)?;
    array.push(pending.request)?;
    array.push(pending.arg)?;
    Ok(array.as_value())
}

/// `answer_request(id, code)`: the game's answer for the request `id`. `true` when
/// it was the latest request and had no answer yet; `false` for a stale id, one
/// already answered or expired, and for a code only the core may give (-4 and
/// anything outside 0, -1, -2, -3). Never raises: a non-Integer argument is a
/// refusal, not an exception.
fn answer_request(id: Value, code: Value) -> bool {
    let (Some(id), Some(code)) = (
        integer(id).and_then(|n| u64::try_from(n).ok()),
        integer(code).and_then(|n| i32::try_from(n).ok()),
    ) else {
        return false;
    };
    #[cfg(target_os = "wasi")]
    return super::guest::answer_request(id, code);
    #[cfg(not(target_os = "wasi"))]
    channel::shared().answer_request(id, code, std::time::Instant::now())
}

/// The Ruby Hash a pick is handed over as.
fn action_hash(ruby: &Ruby, action: Action) -> Result<RHash, Error> {
    let hash = ruby.hash_new();
    hash.aset(ruby.to_symbol("kind"), ruby.to_symbol(action.kind.name()))?;
    hash.aset(ruby.to_symbol("index"), i64::from(action.index))?;
    Ok(hash)
}

/// The game's observation from its four arguments.
fn observation(
    battle_id: Value,
    menu: Value,
    battler: Value,
    menu_id: Value,
) -> Result<Observation, Error> {
    Ok(Observation {
        battle_id: optional_integer(battle_id)?,
        menu_id: optional_integer(menu_id)?.and_then(|n| u64::try_from(n).ok()),
        menu: optional_string(menu)?,
        battler: optional_integer(battler)?,
    })
}

/// nil, or an Integer. Anything else reads as nil, which is "none": a pick is then
/// refused (`NoBattle`, `BattlerChanged`) or dropped, never trusted.
fn optional_integer(value: Value) -> Result<Option<i64>, Error> {
    if value.is_nil() {
        return Ok(None);
    }
    Ok(integer(value))
}

/// An Integer, or `None` for anything else (never a raise: the game is never
/// raised at from here).
fn integer(value: Value) -> Option<i64> {
    <i64 as magnus::TryConvert>::try_convert(value).ok()
}

/// nil, or a String read as UTF-8 (an unreadable one is nil).
fn optional_string(value: Value) -> Result<Option<String>, Error> {
    if value.is_nil() {
        return Ok(None);
    }
    Ok(RString::from_value(value).and_then(|s| s.to_string().ok()))
}
