//! The host's side of the PokeDaisy channel: a small C-ABI over the same
//! [`channel::Channel`] the game's Ruby uses (`channel_ruby.rs`).
//!
//! For a wrapper that hosts the game in another process or thread (a libretro
//! frontend, an Android host): it reads the newest snapshot into a buffer it
//! owns, and submits a typed pick. Neither call touches Ruby, so either may run
//! on any thread; neither unwinds (each body runs under `catch_unwind` and
//! reports [`PANIC`]). The header is `crates/susanoo-app/include/susanoo_companion.h`.
//!
//! Every function is `unsafe extern "C"` because it takes raw pointers from the
//! caller; the caller guarantees they are valid for the call (the header says
//! which may be null).

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::time::Instant;

use super::channel::{self, Action, Kind, Refusal};

/// `susanoo_companion_read`: a snapshot was copied into the caller's buffer.
pub const READ_COPIED: i32 = 0;
/// `susanoo_companion_read`: no snapshot newer than `after_seq`.
pub const READ_UNCHANGED: i32 = 1;
/// `susanoo_companion_read`: the buffer is too small; `*out_len` is the size needed.
pub const READ_TOO_SMALL: i32 = 2;
/// `susanoo_companion_read`: the game has published no snapshot yet.
pub const READ_NONE: i32 = -1;
/// A null pointer the call needs.
pub const BAD_ARGUMENT: i32 = -2;
/// The pick's kind or menu code is not one the protocol has.
pub const BAD_CODE: i32 = -3;
/// The refusals are `-20` and below ([`refusal_code`]).
/// A body panicked (never unwinds into the caller).
pub const PANIC: i32 = -100;
/// `susanoo_companion_context`: the game has published no snapshot yet.
pub const CONTEXT_NONE: i32 = -1;

/// `susanoo_companion_submit`: the pick was accepted (it waits for the game).
pub const SUBMIT_ACCEPTED: i32 = 0;

/// A typed pick, as the panel made it. `battle_id` and `menu` are the values the
/// panel read in the snapshot it answers; the channel checks them against the
/// game's newest snapshot.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SusanooCompanionPick {
    /// 0 `action`, 1 `fight`, 2 `switch`, 3 `back`.
    pub kind: u32,
    /// The index the kind takes (0 for `back`).
    pub index: i32,
    /// The battle's id from the snapshot.
    pub battle_id: i64,
    /// The menu from the snapshot: 0 none (between menus), 1 `command`,
    /// 2 `fight`, 3 `party`, 4 `bag`.
    pub menu: u32,
}

/// The context of the newest snapshot: what a pick must name to be accepted.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SusanooCompanionContext {
    /// The snapshot's sequence number.
    pub seq: u64,
    /// The battle's id; meaningful only when `has_battle` is 1.
    pub battle_id: i64,
    /// 1 when the snapshot shows a battle, else 0.
    pub has_battle: u32,
    /// The menu: `SUSANOO_COMPANION_MENU_*` (0 for none or one the protocol lacks).
    pub menu: u32,
}

/// The game's state at a call, as the game's binding reads it on its own thread.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SusanooCompanionGameState {
    /// The game's frame counter.
    pub frame: u64,
    /// The battle's id; meaningful only when `has_battle` is 1.
    pub battle_id: i64,
    /// 1 when the game is in a battle, else 0.
    pub has_battle: u32,
    /// The game's menu: `SUSANOO_COMPANION_MENU_*` (0 between menus).
    pub menu: u32,
}

/// `susanoo_companion_game_take`: a pick was written to `out`.
pub const TAKE_PICK: i32 = 1;
/// `susanoo_companion_game_take`: no pick to take now.
pub const TAKE_NONE: i32 = 0;

/// The channel's protocol version (`SUSANOO_COMPANION_PROTOCOL`).
#[unsafe(no_mangle)]
pub extern "C" fn susanoo_companion_protocol() -> u32 {
    channel::PROTOCOL
}

/// Copies the newest snapshot published after `after_seq` into `buf` (capacity
/// `cap`), sets `*out_len` to its length and `*out_seq` to its sequence.
///
/// Returns [`READ_COPIED`], [`READ_UNCHANGED`] (nothing newer; nothing written),
/// [`READ_TOO_SMALL`] (`*out_len` set, nothing copied: call again with a larger
/// buffer), [`READ_NONE`], [`BAD_ARGUMENT`] or [`PANIC`]. `buf` may be null when
/// `cap` is 0, to ask for the size.
///
/// # Safety
///
/// `out_len` and `out_seq` must be valid, writable pointers (`out_seq` may be
/// null). When `cap > 0`, `buf` must be valid for `cap` writable bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn susanoo_companion_read(
    after_seq: u64,
    buf: *mut u8,
    cap: usize,
    out_len: *mut usize,
    out_seq: *mut u64,
) -> i32 {
    guarded(|| {
        if out_len.is_null() || (buf.is_null() && cap > 0) {
            return BAD_ARGUMENT;
        }
        let channel = channel::shared();
        let Some(snapshot) = channel.latest() else {
            return READ_NONE;
        };
        if snapshot.seq <= after_seq {
            return READ_UNCHANGED;
        }
        let len = snapshot.json.len();
        // SAFETY: `out_len` is valid (checked above; the caller's guarantee).
        unsafe { *out_len = len };
        if len > cap {
            return READ_TOO_SMALL;
        }
        // SAFETY: `cap >= len` and `buf` is valid for `cap` bytes (the caller's
        // guarantee); the snapshot's bytes and `buf` cannot overlap, since the
        // snapshot is Rust-owned.
        unsafe { std::ptr::copy_nonoverlapping(snapshot.json.as_ptr(), buf, len) };
        if !out_seq.is_null() {
            // SAFETY: `out_seq` is valid when not null (the caller's guarantee).
            unsafe { *out_seq = snapshot.seq };
        }
        READ_COPIED
    })
}

/// Writes the newest snapshot's context to `out`: the battle and menu a pick must
/// name. Returns 0, [`CONTEXT_NONE`] (nothing written), [`BAD_ARGUMENT`] or [`PANIC`].
///
/// # Safety
///
/// `out` must be null or point to a writable [`SusanooCompanionContext`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn susanoo_companion_context(out: *mut SusanooCompanionContext) -> i32 {
    guarded(|| {
        if out.is_null() {
            return BAD_ARGUMENT;
        }
        let channel = channel::shared();
        let Some(snapshot) = channel.latest() else {
            return CONTEXT_NONE;
        };
        let context = SusanooCompanionContext {
            seq: snapshot.seq,
            battle_id: snapshot.battle_id.unwrap_or(0),
            has_battle: u32::from(snapshot.battle_id.is_some()),
            menu: menu_code(snapshot.menu.as_deref()),
        };
        // SAFETY: `out` is non-null and writable for the call (the caller's guarantee).
        unsafe { *out = context };
        0
    })
}

/// Submits a typed pick. Returns [`SUBMIT_ACCEPTED`], or the negative code of
/// the refusal (see [`refusal_code`]), [`BAD_ARGUMENT`], [`BAD_CODE`] or
/// [`PANIC`]. An accepted pick replaces one still pending.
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
        let pick = unsafe { *pick };
        let Some(kind) = Kind::from_code(pick.kind) else {
            return BAD_CODE;
        };
        let Some(menu) = menu_name(pick.menu) else {
            return BAD_CODE;
        };
        let action = Action {
            kind,
            index: pick.index,
        };
        match channel::shared().submit(action, pick.battle_id, menu, Instant::now()) {
            Ok(()) => SUBMIT_ACCEPTED,
            Err(refusal) => refusal_code(refusal),
        }
    })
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

/// The menu a C-ABI menu code stands for; `Some(None)` for "no menu", `None`
/// for a code the protocol does not have.
fn menu_name(code: u32) -> Option<Option<&'static str>> {
    match code {
        0 => Some(None),
        1 => Some(Some("command")),
        2 => Some(Some("fight")),
        3 => Some(Some("party")),
        4 => Some(Some("bag")),
        _ => None,
    }
}

/// Game side: stores the snapshot the game's binding passes, on the game's thread.
/// `json` is the snapshot's JSON (`len` bytes, at most the channel's bound), `protocol`
/// the protocol the binding speaks, `state` the game's frame, battle and menu. Returns
/// [`SUBMIT_ACCEPTED`] (0) when stored, a refusal code, [`BAD_ARGUMENT`], [`BAD_CODE`]
/// or [`PANIC`]. Calls no Ruby.
///
/// # Safety
///
/// `json` must be valid for `len` bytes (it may be null only when `len` is 0), and
/// `state` must be null or point to a valid [`SusanooCompanionGameState`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn susanoo_companion_game_publish(
    json: *const u8,
    len: usize,
    protocol: u32,
    state: *const SusanooCompanionGameState,
) -> i32 {
    guarded(|| {
        if state.is_null() || (json.is_null() && len > 0) {
            return BAD_ARGUMENT;
        }
        // SAFETY: `state` is non-null and valid for the call (the caller's guarantee).
        let state = unsafe { *state };
        let Some(menu) = menu_name(state.menu) else {
            return BAD_CODE;
        };
        let bytes: &[u8] = if len == 0 {
            &[]
        } else {
            // SAFETY: `json` is valid for `len` bytes (the caller's guarantee).
            unsafe { std::slice::from_raw_parts(json, len) }
        };
        let battle = (state.has_battle != 0).then_some(state.battle_id);
        match channel::shared().publish(
            i64::from(protocol),
            bytes,
            state.frame,
            battle,
            menu.map(str::to_string),
            Instant::now(),
        ) {
            Ok(_) => SUBMIT_ACCEPTED,
            Err(refusal) => refusal_code(refusal),
        }
    })
}

/// Game side: takes the pick the panel made, if the game may use it now (the same
/// rules as the Ruby side's `take_action`). On [`TAKE_PICK`] the pick is written to
/// `out` with the battle and menu it was made for. Returns [`TAKE_PICK`],
/// [`TAKE_NONE`], [`BAD_ARGUMENT`], [`BAD_CODE`] or [`PANIC`]. Calls no Ruby.
///
/// # Safety
///
/// `state` must be null or point to a valid [`SusanooCompanionGameState`]; `out`
/// must be null or point to a writable [`SusanooCompanionPick`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn susanoo_companion_game_take(
    state: *const SusanooCompanionGameState,
    out: *mut SusanooCompanionPick,
) -> i32 {
    guarded(|| {
        // Checked before the take: a pick consumed into a null `out` would be lost.
        if state.is_null() || out.is_null() {
            return BAD_ARGUMENT;
        }
        // SAFETY: `state` is non-null and valid for the call (the caller's guarantee).
        let state = unsafe { *state };
        let Some(menu) = menu_name(state.menu) else {
            return BAD_CODE;
        };
        let battle = (state.has_battle != 0).then_some(state.battle_id);
        let taken = channel::shared().take(state.frame, battle, menu);
        let Some(action) = taken else {
            return TAKE_NONE;
        };
        // SAFETY: `out` is non-null and writable for the call (the caller's guarantee).
        unsafe {
            *out = SusanooCompanionPick {
                kind: action.kind.code(),
                index: action.index,
                battle_id: state.battle_id,
                menu: state.menu,
            };
        }
        TAKE_PICK
    })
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
    }
}

/// Runs a body that cannot unwind into the caller: a panic becomes [`PANIC`].
fn guarded(body: impl FnOnce() -> i32) -> i32 {
    catch_unwind(AssertUnwindSafe(body)).unwrap_or(PANIC)
}
