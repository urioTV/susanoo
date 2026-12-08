//! The host's side of the PokeDaisy channel: a small C-ABI over the same
//! [`channel::Channel`] the game's Ruby uses (`channel_ruby.rs`).
//!
//! Five calls, all from any thread, none calling Ruby, none unwinding into the
//! caller (each body runs under `catch_unwind` and a panic returns [`PANIC`]):
//!
//! - [`susanoo_companion_protocol`]: the protocol version.
//! - [`susanoo_companion_read`]: the newest snapshot's JSON *and* its context
//!   (sequence, menu token, battle, battler, menu) in one call, under one lock. The
//!   two can never belong to different snapshots.
//! - [`susanoo_companion_submit`]: a pick, naming the token of the snapshot it
//!   answers.
//! - [`susanoo_companion_request`]: queues one typed request to the game ("save
//!   yourself", "fly to this map", or any code the host agrees on with its
//!   preload: `request.rs`) and returns its id.
//! - [`susanoo_companion_request_result`]: whether that request is still pending,
//!   and the game's own answer code once it is not.
//!
//! The Ruby side is the only producer; there is no game-side C export, because the
//! game runs in the same Magnus VM. The header is
//! `crates/susanoo-app/include/susanoo_companion.h`; the layout is pinned on both
//! sides (`size_of` tests here, `_Static_assert`s in the C test).
//!
//! Every function is `unsafe extern "C"` where it takes raw pointers; the caller
//! guarantees they are valid for the call (the header says which may be null).

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::time::Instant;

use super::channel::{self, Action, Kind, Pick, Refusal, Snapshot};
use super::request;

/// `susanoo_companion_read`: a snapshot was copied into the caller's buffer.
pub const READ_COPIED: i32 = 0;
/// `susanoo_companion_read`: no snapshot newer than `after_seq`; nothing written.
pub const READ_UNCHANGED: i32 = 1;
/// `susanoo_companion_read`: the buffer is too small; `out` holds the size needed.
pub const READ_TOO_SMALL: i32 = 2;
/// `susanoo_companion_read`: the game has published no snapshot yet.
pub const READ_NONE: i32 = -1;
/// A null pointer the call needs, or a `battler` / `menu` code out of range.
pub const BAD_ARGUMENT: i32 = -2;
/// A pick's kind or menu code is not one the protocol has, or (for a request) a
/// request code outside `1..=REQUEST_MAX`.
pub const BAD_CODE: i32 = -3;
/// A body panicked (never unwinds into the caller).
pub const PANIC: i32 = -100;
/// `susanoo_companion_submit`: the pick was accepted (it waits for the game).
pub const SUBMIT_ACCEPTED: i32 = 0;

/// The largest request code the protocol carries (`SUSANOO_COMPANION_REQUEST_MAX`):
/// any code in `1..=REQUEST_MAX` is transported, whether or not it is one of the
/// well-known ones below.
pub const REQUEST_MAX: u32 = request::MAX;
/// The request codes (`SUSANOO_COMPANION_REQUEST_*`), well-known ones: the game
/// saves through its own save routine. `arg` unused (0).
pub const REQUEST_SAVE: u32 = request::SAVE;
/// The game heals the party through its own routine. `arg` unused (0).
pub const REQUEST_HEAL: u32 = request::HEAL;
/// The game opens its own Pokémon storage PC on the field. `arg` unused (0).
pub const REQUEST_PC: u32 = request::PC;
/// The game flies the player to the destination `arg` names (the id is the host's
/// convention).
pub const REQUEST_FLY: u32 = request::FLY;
/// The game lights the field up with Flash. `arg` unused (0).
pub const REQUEST_FLASH: u32 = request::FLASH;
/// The game uses a Repel. `arg` unused (0).
pub const REQUEST_REPEL: u32 = request::REPEL;
/// The game mounts or dismounts the bicycle. `arg` unused (0).
pub const REQUEST_BIKE: u32 = request::BIKE;
/// The game uses the fishing rod. `arg` unused (0).
pub const REQUEST_ROD: u32 = request::ROD;
/// The game turns wild encounters on (`arg` 1) or off (`arg` 0).
pub const REQUEST_WILD: u32 = request::WILD;
/// `susanoo_companion_request`: the request was queued; `*out_id` is its id.
pub const REQUEST_ACCEPTED: i32 = 0;
/// `susanoo_companion_request`: another request is queued or taken, unanswered.
pub const REQUEST_BUSY: i32 = -40;
/// `susanoo_companion_request_result`: the id is not the latest request (a newer
/// one replaced it, or a new run began).
pub const REQUEST_UNKNOWN: i32 = -41;
/// `susanoo_companion_request`: the game never took a request this run, so its
/// preload has no request support.
pub const REQUEST_NO_GAME: i32 = -42;
/// `susanoo_companion_request_result`: queued, or taken and not yet answered.
pub const REQUEST_PENDING: i32 = 1;
/// `susanoo_companion_request_result`: answered; `*out_code` holds the code.
pub const REQUEST_ANSWERED: i32 = 0;

/// The snapshot a read copied, and the context it was published under. Written
/// by `susanoo_companion_read` together with the JSON.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SusanooCompanionSnapshot {
    /// The snapshot's sequence number: pass it back as `after_seq` for the next read.
    pub seq: u64,
    /// The menu incarnation's token: a pick must name it.
    pub token: u64,
    /// The battle's id; meaningful only when `has_battle` is 1.
    pub battle_id: i64,
    /// The JSON's length in bytes.
    pub len: usize,
    /// The battler whose menu this is, or -1.
    pub battler: i32,
    /// 1 when the snapshot shows a battle, else 0.
    pub has_battle: u32,
    /// The menu: `SUSANOO_COMPANION_MENU_*` (0 for none or one the protocol lacks).
    pub menu: u32,
}

/// A typed pick, as the panel made it, naming the snapshot it answers.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SusanooCompanionPick {
    /// 0 `action`, 1 `fight`, 2 `switch`, 3 `back`.
    pub kind: u32,
    /// The index the kind takes (0 for `back`).
    pub index: i32,
    /// The battler whose menu the panel was shown, or -1 for none.
    pub battler: i32,
    /// The menu the panel was shown: 1 `command`, 2 `fight`, 3 `party`, 4 `bag`.
    /// 0 is not a menu a pick can answer.
    pub menu: u32,
    /// The battle the panel was shown.
    pub battle_id: i64,
    /// The `token` of the snapshot the panel read.
    pub token: u64,
}

/// The channel's protocol version (`SUSANOO_COMPANION_PROTOCOL`).
#[unsafe(no_mangle)]
pub extern "C" fn susanoo_companion_protocol() -> u32 {
    channel::PROTOCOL
}

/// Reads the newest snapshot if it is newer than `after_seq`. On
/// [`READ_COPIED`] and [`READ_TOO_SMALL`] `*out` is written with the snapshot's
/// context and length, and [`READ_COPIED`] also copies the JSON to `buf` (capacity
/// `cap`). `buf` may be null only when `cap` is 0, to ask for the size.
///
/// Returns [`READ_COPIED`], [`READ_UNCHANGED`] (nothing written), [`READ_TOO_SMALL`]
/// (retry with `out->len` bytes), [`READ_NONE`] (nothing written), [`BAD_ARGUMENT`]
/// or [`PANIC`].
///
/// # Safety
///
/// `out` must be a valid, writable [`SusanooCompanionSnapshot`]. When `cap > 0`,
/// `buf` must be valid for `cap` writable bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn susanoo_companion_read(
    after_seq: u64,
    buf: *mut u8,
    cap: usize,
    out: *mut SusanooCompanionSnapshot,
) -> i32 {
    guarded(|| {
        if out.is_null() || (buf.is_null() && cap > 0) {
            return BAD_ARGUMENT;
        }
        // One lock for the whole call: the JSON and its context are one snapshot.
        let channel = channel::shared();
        let Some(snapshot) = channel.latest() else {
            return READ_NONE;
        };
        if snapshot.seq <= after_seq {
            return READ_UNCHANGED;
        }
        let header = header_of(snapshot);
        // SAFETY: `out` is non-null and writable (the caller's guarantee).
        unsafe { *out = header };
        if header.len > cap {
            return READ_TOO_SMALL;
        }
        // SAFETY: `cap >= len` and `buf` is valid for `cap` bytes (the caller's
        // guarantee); the snapshot is Rust-owned, so the two cannot overlap.
        unsafe { std::ptr::copy_nonoverlapping(snapshot.json.as_ptr(), buf, header.len) };
        READ_COPIED
    })
}

/// Submits a typed pick for the game's menu incarnation `pick->token`. Returns
/// [`SUBMIT_ACCEPTED`], a refusal code (see [`refusal_code`]), [`BAD_ARGUMENT`],
/// [`BAD_CODE`] or [`PANIC`]. An accepted pick replaces one still pending.
///
/// # Safety
///
/// `pick` must be null or point to a valid [`SusanooCompanionPick`] for the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn susanoo_companion_submit(pick: *const SusanooCompanionPick) -> i32 {
    guarded(|| {
        if pick.is_null() {
            return BAD_ARGUMENT;
        }
        // SAFETY: `pick` is non-null and valid for the call (the caller's guarantee).
        let raw = unsafe { *pick };
        let Some(kind) = Kind::from_code(raw.kind) else {
            return BAD_CODE;
        };
        let Some(menu) = menu_name(raw.menu) else {
            return BAD_CODE;
        };
        let battler = match raw.battler {
            -1 => None,
            n if n >= 0 => Some(i64::from(n)),
            _ => return BAD_CODE,
        };
        let pick = Pick {
            action: Action {
                kind,
                index: raw.index,
            },
            token: raw.token,
            battle_id: raw.battle_id,
            battler,
            menu: menu.to_string(),
        };
        match channel::shared().submit(&pick, Instant::now()) {
            Ok(()) => SUBMIT_ACCEPTED,
            Err(refusal) => refusal_code(refusal),
        }
    })
}

/// Queues one typed request for the game and writes its non-zero id to `out_id`.
/// Any code in `1..=REQUEST_MAX` is accepted and carried as it is: [`REQUEST_SAVE`],
/// [`REQUEST_HEAL`], [`REQUEST_PC`], [`REQUEST_FLY`], the other well-known ones, or
/// a code the host and its preload agreed on. What a code means — and whether its
/// `arg` is used (FLY carries a destination id, WILD 0 or 1) — is the host's
/// business, not this library's.
/// The game's preload takes it with `SusanooCompanionChannel.take_request` on the
/// game thread and answers with `answer_request`; the answer is read with
/// [`susanoo_companion_request_result`].
///
/// Returns [`REQUEST_ACCEPTED`] (`*out_id` written), [`BAD_ARGUMENT`] (a null
/// `out_id`), [`BAD_CODE`] (a code outside `1..=REQUEST_MAX`: 0, or above the
/// maximum), [`REQUEST_BUSY`] (the last request is queued or taken and
/// unanswered), [`REQUEST_NO_GAME`] (the game never took a request this run: its
/// preload has no request support) or [`PANIC`].
///
/// A request the game does not take within ten seconds (wall clock) is answered
/// by the core with `SUSANOO_COMPANION_ANSWER_EXPIRED`; see `request.rs`.
///
/// # Safety
///
/// `out_id`, when non-null, must point to a writable `uint64_t`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn susanoo_companion_request(
    request: u32,
    arg: i32,
    out_id: *mut u64,
) -> i32 {
    guarded(|| {
        if out_id.is_null() {
            return BAD_ARGUMENT;
        }
        // The lock is the call's alone: `out_id` is written once it is released.
        let queued = channel::shared().request(request, arg, Instant::now());
        match queued {
            Ok(id) => {
                // SAFETY: `out_id` is non-null and writable (the caller's guarantee).
                unsafe { *out_id = id };
                REQUEST_ACCEPTED
            }
            Err(request::Refusal::Unknown) => BAD_CODE,
            Err(request::Refusal::Busy) => REQUEST_BUSY,
            Err(request::Refusal::NoGame) => REQUEST_NO_GAME,
        }
    })
}

/// How the request `id` stands: [`REQUEST_PENDING`] while the game has not
/// answered (queued, or taken and running), [`REQUEST_ANSWERED`] with `*out_code`
/// written (the game's code: 0 OK, -1 NOT_NOW, -2 UNSUPPORTED, -3 FAILED; or -4
/// EXPIRED, the core's own), [`REQUEST_UNKNOWN`] when `id` is not the latest
/// request, [`BAD_ARGUMENT`] (a null `out_code`) or [`PANIC`].
///
/// # Safety
///
/// `out_code`, when non-null, must point to a writable `int32_t`. It is written
/// only on [`REQUEST_ANSWERED`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn susanoo_companion_request_result(id: u64, out_code: *mut i32) -> i32 {
    guarded(|| {
        if out_code.is_null() {
            return BAD_ARGUMENT;
        }
        let status = channel::shared().request_result(id, Instant::now());
        match status {
            request::Status::Answered(code) => {
                // SAFETY: `out_code` is non-null and writable (the caller's guarantee).
                unsafe { *out_code = code };
                REQUEST_ANSWERED
            }
            request::Status::Pending => REQUEST_PENDING,
            request::Status::Unknown => REQUEST_UNKNOWN,
        }
    })
}

/// The header of a snapshot: its context, and its length.
fn header_of(snapshot: &Snapshot) -> SusanooCompanionSnapshot {
    let observation = &snapshot.observation;
    SusanooCompanionSnapshot {
        seq: snapshot.seq,
        token: snapshot.token,
        battle_id: observation.battle_id.unwrap_or(0),
        len: snapshot.json.len(),
        battler: observation
            .battler
            .and_then(|b| i32::try_from(b).ok())
            .unwrap_or(-1),
        has_battle: u32::from(observation.battle_id.is_some()),
        menu: menu_code(observation.menu.as_deref()),
    }
}

/// The C-ABI code of a menu the panel can answer; 0 for none or any other.
fn menu_code(menu: Option<&str>) -> u32 {
    match menu {
        Some("command") => 1,
        Some("fight") => 2,
        Some("party") => 3,
        Some("bag") => 4,
        _ => 0,
    }
}

/// The menu a C-ABI menu code stands for; `None` for a code the protocol lacks
/// (0 included: a pick always names a menu).
fn menu_name(code: u32) -> Option<&'static str> {
    match code {
        1 => Some("command"),
        2 => Some("fight"),
        3 => Some("party"),
        4 => Some("bag"),
        _ => None,
    }
}

/// The C-ABI code of a refusal (negative, stable: part of the protocol).
pub fn refusal_code(refusal: Refusal) -> i32 {
    match refusal {
        Refusal::NoSnapshot => -20,
        Refusal::Stale => -21,
        Refusal::NoBattle => -22,
        Refusal::BattleChanged => -23,
        Refusal::MenuChanged => -24,
        Refusal::WrongMenu => -25,
        Refusal::BadIndex => -26,
        Refusal::Protocol => -27,
        Refusal::Empty => -28,
        Refusal::TooLarge => -29,
        Refusal::NotAnObject => -30,
        Refusal::IncarnationChanged => -31,
        Refusal::BattlerChanged => -32,
    }
}

/// Runs a body that cannot unwind into the caller: a panic becomes [`PANIC`].
fn guarded(body: impl FnOnce() -> i32) -> i32 {
    catch_unwind(AssertUnwindSafe(body)).unwrap_or(PANIC)
}
