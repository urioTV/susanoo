//! The host's requests to the game: "save yourself", "heal the party", "fly to
//! this map", through the game's own routines.
//!
//! Everything else in the channel runs one way: the game publishes snapshots and
//! takes picks. A *request* is the host asking the game to do one thing, and the
//! answer is the game's own: the number its routine returned. Nothing here knows
//! what a save, a heal or a flight is — what a code means in Essentials lives in
//! the host's preload (`docs/companion-channel.md`), never in Susanoo: this module
//! only checks the code is in range ([`carried`]) and carries it.
//!
//! # Rules
//!
//! - **One at a time.** The latest request is queued, then taken by the game,
//!   then answered. A second request while the latest is queued or taken is
//!   refused as busy. Once it is answered — by the game, or by the core's own
//!   expiry — the next one is accepted, and the answered id becomes unknown.
//! - **Numbered.** Every accepted request gets a fresh, non-zero id, counted
//!   across runs: an answer for an id of an earlier run can never be mistaken for
//!   the current one.
//! - **A taker must exist.** Requests are usable once the preload took one at
//!   least once in this run ([`Requests::take`]). Without that the host is told
//!   the game has no request support ([`Refusal::NoGame`]) instead of queueing a
//!   request nobody will ever read.
//! - **Expiry is the core's.** A request the game has not taken within
//!   [`REQUEST_TTL`] is answered [`EXPIRED`] by the core, so the host is never
//!   left waiting on a game that will not take it. The deadline is the wall
//!   clock, not the game's frames: `take_request` carries no frame number, and a
//!   frozen game (its frames stopped) must expire too. A request that *was*
//!   taken has no core deadline: the game is inside its own routine and its
//!   answer is the only honest end (see the gaps in `docs/companion-channel.md`).
//! - **Typed.** The request is a code plus one integer argument, and the answer
//!   is one integer code. No text crosses either way.
//!
//! This module is plain Rust: no magnus, no Ruby. It lives inside the channel
//! ([`super::channel::Channel`]), behind the same mutex, so the game and the
//! host see one queue.

use std::time::{Duration, Instant};

/// The largest request code the protocol carries (the C-ABI's
/// `SUSANOO_COMPANION_REQUEST_MAX`). Any code in `1..=MAX` is transported; the
/// meanings up to [`WILD`] are the well-known ones below, and everything above
/// them is the host's and its preload's to agree on.
pub const MAX: u32 = 1023;

// The well-known request codes (the C-ABI's `SUSANOO_COMPANION_REQUEST_*`). They
// are documentation for the core: it never interprets any of them, it only carries
// the code and its argument to the host's preload.

/// The game saves through its own save routine; `arg` is unused (pass 0).
pub const SAVE: u32 = 1;
/// The game heals the party through its own routine (the host's preload decides
/// which: Essentials' `pbHealAll` / `$player.heal_party`); `arg` unused (0).
pub const HEAL: u32 = 2;
/// The game opens its own Pokémon storage PC on the field (Essentials'
/// `pbPokeCenterPC`); `arg` unused (0).
pub const PC: u32 = 3;
/// The game flies the player to the destination `arg` names (the id is the
/// host's convention), through its own fly routine.
pub const FLY: u32 = 4;
/// The game lights the field up with Flash; `arg` unused (0).
pub const FLASH: u32 = 5;
/// The game uses a Repel; `arg` unused (0).
pub const REPEL: u32 = 6;
/// The game mounts or dismounts the bicycle; `arg` unused (0).
pub const BIKE: u32 = 7;
/// The game uses the fishing rod; `arg` unused (0).
pub const ROD: u32 = 8;
/// The game turns wild encounters on (`arg` 1) or off (`arg` 0).
pub const WILD: u32 = 9;

/// Whether `request` is a code this protocol carries: anything in `1..=MAX`.
/// The codes are data: the core checks the range and never interprets a code, so
/// a host and its preload can add a field action without a core release.
pub fn carried(request: u32) -> bool {
    matches!(request, 1..=MAX)
}

/// How long a queued request waits for the game to take it (wall clock).
pub const REQUEST_TTL: Duration = Duration::from_secs(10);

/// The game saved.
pub const OK: i32 = 0;
/// Not now (the game is not on the field, or busy with something else): retry.
pub const NOT_NOW: i32 = -1;
/// The game has no such routine.
pub const UNSUPPORTED: i32 = -2;
/// The routine raised, or returned false.
pub const FAILED: i32 = -3;
/// The core's own: nobody took the request in time. A game may not answer it.
pub const EXPIRED: i32 = -4;

/// The answer codes a game may give. [`EXPIRED`] is the core's alone.
fn answerable(code: i32) -> bool {
    matches!(code, OK | NOT_NOW | UNSUPPORTED | FAILED)
}

/// One request, as the game takes it: the id its answer must name, the kind and
/// the typed argument.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pending {
    /// Non-zero, fresh per request across runs: the answer names it.
    pub id: u64,
    /// The request code ([`SAVE`], [`FLY`], or one the host chose: any value in
    /// `1..=MAX`).
    pub request: u32,
    /// The code's argument, carried verbatim. Unused (0) for the codes that take
    /// none; [`FLY`] carries the host's destination id and [`WILD`] 0 (off) or 1
    /// (on). The core never reads it.
    pub arg: i32,
}

/// Why a request was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// The request code is outside `1..=MAX` (0, or above [`MAX`]).
    Unknown,
    /// The latest request is queued or taken and not yet answered.
    Busy,
    /// The game never took a request this run: its preload has no request support.
    NoGame,
}

/// How the latest request stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    /// Queued, or taken by the game and not yet answered.
    Pending,
    /// Answered: the game's code, or the core's [`EXPIRED`].
    Answered(i32),
    /// Not the latest request (replaced by a newer one, or forgotten by a new
    /// run).
    Unknown,
}

/// Where one request stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    /// Waiting for the game to take it; the expiry counts from `queued`.
    Queued,
    /// The game took it and is running it.
    Taken,
    /// Done: a game code, or the core's [`EXPIRED`].
    Answered(i32),
}

impl State {
    fn answered(self) -> bool {
        matches!(self, State::Answered(_))
    }
}

/// The latest request and its state.
#[derive(Clone, Copy, Debug)]
struct Slot {
    request: Pending,
    state: State,
    /// When it was queued: the [`REQUEST_TTL`] counts from here.
    queued: Instant,
}

/// The request queue: at most one request, the id counter and the taker flag.
#[derive(Debug)]
pub struct Requests {
    /// The next id. Counted across runs and never reset, so an id is never
    /// reused; it saturates rather than wrapping (a process cannot reach that).
    next_id: u64,
    latest: Option<Slot>,
    /// Set by the game's first [`Requests::take`] of the run, which is how the
    /// host learns the preload supports requests.
    taker: bool,
}

impl Default for Requests {
    fn default() -> Self {
        Self::new()
    }
}

impl Requests {
    pub const fn new() -> Requests {
        Requests {
            next_id: 1,
            latest: None,
            taker: false,
        }
    }

    /// Queues `request` (with its typed `arg`) for the game. `Ok(id)` is the
    /// fresh non-zero id the answer will name.
    pub fn request(&mut self, request: u32, arg: i32, now: Instant) -> Result<u64, Refusal> {
        if !carried(request) {
            return Err(Refusal::Unknown);
        }
        if !self.taker {
            return Err(Refusal::NoGame);
        }
        self.expire(now);
        if self.latest.is_some_and(|slot| !slot.state.answered()) {
            return Err(Refusal::Busy);
        }
        let id = self.next_id;
        self.next_id = self.next_id.saturating_add(1);
        self.latest = Some(Slot {
            request: Pending { id, request, arg },
            state: State::Queued,
            queued: now,
        });
        Ok(id)
    }

    /// The state of the request `id`. Only the latest request is known: an older
    /// id — replaced by a newer request, or forgotten by a new run — is
    /// [`Status::Unknown`].
    pub fn result(&mut self, id: u64, now: Instant) -> Status {
        self.expire(now);
        match self.latest {
            Some(slot) if slot.request.id == id => match slot.state {
                State::Answered(code) => Status::Answered(code),
                State::Queued | State::Taken => Status::Pending,
            },
            _ => Status::Unknown,
        }
    }

    /// The game takes the queued request: `Some` once, then `None` while it runs
    /// and after it is answered. Taking marks this run as having a request taker,
    /// even when there is nothing to take.
    pub fn take(&mut self, now: Instant) -> Option<Pending> {
        self.taker = true;
        self.expire(now);
        let slot = self.latest.as_mut()?;
        if slot.state != State::Queued {
            return None;
        }
        slot.state = State::Taken;
        Some(slot.request)
    }

    /// The game's answer for `id`. `false` for an id that is not the latest, for
    /// a request already answered (or expired), and for a code only the core may
    /// give ([`EXPIRED`], or anything outside the four game codes).
    pub fn answer(&mut self, id: u64, code: i32, now: Instant) -> bool {
        if !answerable(code) {
            return false;
        }
        self.expire(now);
        let Some(slot) = self.latest.as_mut() else {
            return false;
        };
        if slot.request.id != id || slot.state.answered() {
            return false;
        }
        slot.state = State::Answered(code);
        true
    }

    /// A new run: the latest request and the taker flag are forgotten. The id
    /// counter keeps counting, so an answer meant for the last run names nothing
    /// here.
    pub fn clear(&mut self) {
        self.latest = None;
        self.taker = false;
    }

    /// Answers [`EXPIRED`] a request the game has not taken in time. Checked on
    /// every call, so a request nobody will take never holds the queue busy and
    /// the host's next poll sees the core's own code. A taken request is left
    /// alone: the game is running it.
    fn expire(&mut self, now: Instant) {
        let Some(slot) = self.latest.as_mut() else {
            return;
        };
        if slot.state == State::Queued && now.saturating_duration_since(slot.queued) >= REQUEST_TTL
        {
            slot.state = State::Answered(EXPIRED);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The game took a request once: from then on the host may queue one. (Every
    /// `take_request` call does this, even when nothing is queued.)
    fn game_takes(requests: &mut Requests, now: Instant) {
        assert_eq!(requests.take(now), None, "nothing was queued");
    }

    fn queued(requests: &mut Requests, now: Instant) -> u64 {
        requests.request(SAVE, 0, now).expect("queued")
    }

    #[test]
    fn a_request_needs_a_code_in_range_and_a_taker() {
        let now = Instant::now();
        let mut requests = Requests::new();
        assert_eq!(requests.request(SAVE, 0, now), Err(Refusal::NoGame));
        assert_eq!(requests.request(MAX, 0, now), Err(Refusal::NoGame));
        game_takes(&mut requests, now);
        assert_eq!(requests.request(0, 0, now), Err(Refusal::Unknown));
        assert_eq!(requests.request(MAX + 1, 0, now), Err(Refusal::Unknown));
        assert_eq!(requests.request(SAVE, 0, now), Ok(1));
        assert_eq!(requests.latest.expect("queued").request.arg, 0);
        assert_eq!(
            requests.request(SAVE, 7, now),
            Err(Refusal::Busy),
            "one at a time"
        );
    }

    #[test]
    fn any_code_in_range_is_transported_and_one_outside_it_is_not() {
        let now = Instant::now();
        let mut requests = Requests::new();
        game_takes(&mut requests, now);
        // The well-known codes keep their numbers; the range's end is carried too,
        // so a host and its preload can add a field action without a core release.
        assert_eq!((SAVE, HEAL, PC), (1, 2, 3));
        assert_eq!((FLY, FLASH, REPEL, BIKE, ROD, WILD), (4, 5, 6, 7, 8, 9));
        assert_eq!(MAX, 1023);
        for (code, arg) in [(SAVE, 0), (HEAL, 0), (PC, 0), (MAX, 0), (1000, 42)] {
            let id = requests.request(code, arg, now).expect("queued");
            let taken = requests.take(now).expect("the game takes it");
            assert_eq!((taken.id, taken.request, taken.arg), (id, code, arg));
            assert!(requests.answer(id, OK, now));
            assert_eq!(requests.result(id, now), Status::Answered(OK));
        }
        for outside in [0, MAX + 1, u32::MAX] {
            assert_eq!(
                requests.request(outside, 0, now),
                Err(Refusal::Unknown),
                "code {outside} is outside 1..=MAX"
            );
        }
    }

    #[test]
    fn the_argument_is_carried_verbatim() {
        let now = Instant::now();
        let mut requests = Requests::new();
        game_takes(&mut requests, now);
        // The core never reads the argument: it is the code's business, and the
        // well-known codes use it differently.
        for (code, arg) in [
            (HEAL, 0),
            (PC, 7),
            (FLY, 12),
            (WILD, 1),
            (WILD, 0),
            (MAX, -5),
        ] {
            let id = requests.request(code, arg, now).expect("queued");
            let taken = requests.take(now).expect("taken");
            assert_eq!((taken.request, taken.arg), (code, arg));
            assert!(requests.answer(id, OK, now));
        }
    }

    #[test]
    fn the_latest_request_is_busy_until_answered_and_then_unknown() {
        let now = Instant::now();
        let mut requests = Requests::new();
        game_takes(&mut requests, now);
        let first = queued(&mut requests, now);
        assert_eq!(requests.result(first, now), Status::Pending);
        assert_eq!(requests.result(first + 1, now), Status::Unknown);

        // Taken but unanswered is still pending, and still busy.
        let taken = requests.take(now).expect("the game takes it");
        assert_eq!(taken.id, first);
        assert_eq!(taken.request, SAVE);
        assert!(requests.take(now).is_none(), "taken once only");
        assert_eq!(requests.result(first, now), Status::Pending);
        assert_eq!(requests.request(SAVE, 0, now), Err(Refusal::Busy));

        // Answered: the code is the game's, the next request gets a new id.
        assert!(requests.answer(first, FAILED, now));
        assert_eq!(requests.result(first, now), Status::Answered(FAILED));
        let second = queued(&mut requests, now);
        assert!(second > first, "ids count up, never reused");
        assert_eq!(requests.result(first, now), Status::Unknown);
        assert_eq!(requests.result(second, now), Status::Pending);
        assert!(
            !requests.answer(first, OK, now),
            "the first one has been replaced"
        );
        assert!(
            requests.answer(second, OK, now),
            "the second, by its own id"
        );
        assert_eq!(requests.result(second, now), Status::Answered(OK));
    }

    #[test]
    fn a_stale_or_core_only_answer_is_refused() {
        let now = Instant::now();
        let mut requests = Requests::new();
        game_takes(&mut requests, now);
        let id = queued(&mut requests, now);
        assert!(!requests.answer(id + 1, OK, now), "not the latest");
        assert!(!requests.answer(id, EXPIRED, now), "the core's own code");
        assert!(!requests.answer(id, 1, now), "not a protocol code");
        assert!(!requests.answer(0, OK, now));
        assert!(requests.answer(id, NOT_NOW, now));
        assert!(!requests.answer(id, OK, now), "answered already");
        assert!(!requests.answer(id, EXPIRED, now));
        assert_eq!(requests.result(id, now), Status::Answered(NOT_NOW));
    }

    #[test]
    fn an_untaken_request_expires_with_the_cores_code() {
        let start = Instant::now();
        let mut requests = Requests::new();
        game_takes(&mut requests, start);
        let id = queued(&mut requests, start);
        let almost = start + REQUEST_TTL - Duration::from_millis(1);
        assert_eq!(requests.result(id, almost), Status::Pending);
        let late = start + REQUEST_TTL;
        assert_eq!(requests.result(id, late), Status::Answered(EXPIRED));
        assert!(requests.take(late).is_none(), "too late to take");
        assert!(!requests.answer(id, OK, late), "expired is final");
        // Expiry frees the queue: the host may ask again.
        let next = queued(&mut requests, late);
        assert!(next > id);
        assert_eq!(requests.result(next, late), Status::Pending);
    }

    #[test]
    fn a_taken_request_has_no_deadline() {
        let start = Instant::now();
        let mut requests = Requests::new();
        game_takes(&mut requests, start);
        let id = queued(&mut requests, start);
        assert!(requests.take(start + Duration::from_secs(1)).is_some());
        let much_later = start + Duration::from_secs(3600);
        assert_eq!(requests.result(id, much_later), Status::Pending);
        assert!(
            requests.answer(id, OK, much_later),
            "a slow save still counts"
        );
    }

    #[test]
    fn a_new_run_forgets_the_request_but_not_the_ids() {
        let now = Instant::now();
        let mut requests = Requests::new();
        game_takes(&mut requests, now);
        let first = queued(&mut requests, now);
        requests.clear();
        assert_eq!(requests.result(first, now), Status::Unknown);
        assert_eq!(
            requests.request(SAVE, 0, now),
            Err(Refusal::NoGame),
            "the taker is per run too"
        );
        assert_eq!(requests.take(now), None, "forgotten");
        game_takes(&mut requests, now);
        let second = queued(&mut requests, now);
        assert!(second > first, "ids count across runs");
    }
}
