//! The PokeDaisy channel: a versioned, typed and bounded transport between a
//! game's Ruby preload and the host that shows the PC companion.
//!
//! It replaces the heap mailbox PokeDaisy's preload writes today (a magic
//! string the host scans the core's memory for): the preload hands its
//! snapshot over with a call, and takes the companion's picks back with a call.
//! Nothing here scans memory, evaluates Ruby or touches the game's objects.
//!
//! # Menu incarnations
//!
//! A pick is answered by the game's *menu incarnation*: one visible entry into
//! one battle menu, for one battler, in one battle. A menu that is shown again
//! (the same command menu next turn, the same menu re-entered, another
//! battler's menu, a new battle or a replayed round) is a new incarnation, and a
//! pick made for the old one must not reach the new one.
//!
//! Every observation the game makes is `(battle, menu entry, menu, battler)`.
//! The game's menu entry counter (`menu_id`) is bumped on every entry, so two
//! entries into the same menu always differ. The channel gives each distinct
//! observation a *token*:
//!
//! - contiguous identical observations keep their token, so repeated snapshots
//!   never invalidate a pick;
//! - any change of the observation (a new entry, another menu, another battler,
//!   a battle ending or starting, the menu closing) gives a new token. Tokens
//!   are never reused, not even across runs ([`Channel::clear`]).
//!
//! The game observes every frame ([`Channel::take`]), so a menu that closes
//! and reopens between two snapshots still changes the token. A snapshot
//! carries the token it was published under, and a pick names that token; a
//! pick whose token is no longer the current one is refused, whatever the
//! host read and whenever.
//!
//! # Other rules
//!
//! - **Bounded.** One snapshot (the newest, at most [`MAX_SNAPSHOT_BYTES`] of
//!   JSON) and one pending pick. Nothing grows.
//! - **Fresh.** A snapshot older than [`SNAPSHOT_FRESH`] (wall clock) refuses a
//!   pick: the game has stopped publishing. A pending pick expires after
//!   [`ACTION_TTL_FRAMES`] game frames, counted on the game's own clock.
//! - **Typed.** A pick is `action`, `fight`, `switch` or `back` with an index,
//!   never a line of Ruby.
//!
//! # Requests, the other direction
//!
//! One thing the host may ask the game to *do*: save itself, heal the party or
//! open its PC, through the game's own routine (`request.rs`). It is typed and
//! numbered like a pick, it carries the game's own answer code back, and only one
//! may be queued or taken at a time. The rule this file keeps for it is the same
//! as for a pick: the channel only carries the request and the number, never a
//! line of Ruby and never any game logic.
//!
//! This module is plain Rust: no magnus, no Ruby. The Ruby glue is
//! `channel_ruby.rs`, the host's C-ABI is `abi.rs`; both reach the same
//! [`Channel`] behind one mutex that is never held while Ruby runs.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use super::request::Refusal as RequestRefusal;
use super::request::{Pending as PendingRequest, Requests, Status};

/// The protocol version of this channel. The preload checks it before using the
/// channel; a different number means the preload falls back to its old path.
pub const PROTOCOL: u32 = 1;

/// The largest snapshot JSON the channel keeps (PokeDaisy's own mailbox size).
pub const MAX_SNAPSHOT_BYTES: usize = 256 * 1024;

/// How old the newest snapshot may be before a pick is refused. Not a latency
/// budget: picks made on a repeated snapshot of the same incarnation are fine
/// for as long as the game keeps publishing within this bound.
pub const SNAPSHOT_FRESH: Duration = Duration::from_secs(2);

/// How many game frames a pending pick waits for its menu before it is dropped
/// (PokeDaisy's `PICK_FRAMES`: three seconds at 60 fps).
pub const ACTION_TTL_FRAMES: u64 = 180;

/// What a pick asks the game to do. The codes are the C-ABI's (`abi.rs`) and
/// the names are the Ruby symbols; both are part of the protocol.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// The command menu's entry: 0 FIGHT, 1 BAG, 2 POKéMON, 3 RUN.
    Action,
    /// A move in the fight menu: its index in the active battler's moves.
    Fight,
    /// A party slot to switch to (0..6), through the battle's own checks.
    Switch,
    /// Leaves the fight menu for the command menu.
    Back,
}

impl Kind {
    /// The C-ABI's code for a kind (`abi.rs`).
    pub fn from_code(code: u32) -> Option<Kind> {
        match code {
            0 => Some(Kind::Action),
            1 => Some(Kind::Fight),
            2 => Some(Kind::Switch),
            3 => Some(Kind::Back),
            _ => None,
        }
    }

    /// The name the Ruby side sees (`:action`, `:fight`, ...).
    pub fn name(self) -> &'static str {
        match self {
            Kind::Action => "action",
            Kind::Fight => "fight",
            Kind::Switch => "switch",
            Kind::Back => "back",
        }
    }

    /// The indices a kind may carry. `back` carries none; its index is 0.
    fn index_range(self) -> std::ops::RangeInclusive<i32> {
        match self {
            Kind::Action | Kind::Fight => 0..=3,
            Kind::Switch => 0..=5,
            Kind::Back => 0..=0,
        }
    }

    /// The menu a pick is answered in. A switch is picked from the command menu
    /// (POKéMON, then the party) or from the party screen itself.
    fn accepts_menu(self, menu: &str) -> bool {
        match self {
            Kind::Action => menu == "command",
            Kind::Fight => menu == "fight",
            Kind::Switch => menu == "command" || menu == "party",
            Kind::Back => menu == "fight",
        }
    }
}

/// One typed pick, as the host made it: the menu incarnation it answers (`token`)
/// and the battle, battler and menu it was shown.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pick {
    pub action: Action,
    /// The token of the snapshot the panel read.
    pub token: u64,
    pub battle_id: i64,
    /// The battler whose menu this is (`None` when the menu names none).
    pub battler: Option<i64>,
    /// The menu the panel was shown: `command`, `fight`, `party` or `bag`.
    pub menu: String,
}

/// One pick the game may take: its kind and index.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Action {
    pub kind: Kind,
    pub index: i32,
}

/// Why the channel refused something. Each variant is one stable C-ABI code
/// (`abi.rs`); the Ruby side only sees `false` / `nil`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// The preload speaks another protocol version.
    Protocol,
    /// Empty JSON.
    Empty,
    /// JSON larger than [`MAX_SNAPSHOT_BYTES`].
    TooLarge,
    /// Not a JSON object (a snapshot is a Hash).
    NotAnObject,
    /// No snapshot has been published since the run started.
    NoSnapshot,
    /// The newest snapshot is older than [`SNAPSHOT_FRESH`].
    Stale,
    /// The game is in no battle.
    NoBattle,
    /// The pick's token is not the current menu incarnation: the menu was left,
    /// re-entered, changed, or the battle moved on.
    IncarnationChanged,
    /// The pick names another battle than the current incarnation's.
    BattleChanged,
    /// The pick names another menu than the current incarnation's.
    MenuChanged,
    /// The pick names another battler than the current incarnation's.
    BattlerChanged,
    /// The menu does not take this kind of pick.
    WrongMenu,
    /// The index is outside the kind's range, or past the active battler's
    /// moves or the party, or those counts are not in the snapshot.
    BadIndex,
}

/// The game's observation at one call: its battle, its menu entry, its menu and
/// its battler. Two equal observations are the same incarnation.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(
    any(target_os = "wasi", feature = "wasm-host"),
    derive(serde::Serialize, serde::Deserialize)
)]
pub struct Observation {
    pub battle_id: Option<i64>,
    /// The game's menu entry counter; it changes on every entry into a menu.
    pub menu_id: Option<u64>,
    pub menu: Option<String>,
    pub battler: Option<i64>,
}

impl Observation {
    /// A menu without its entry counter cannot be told apart from the same
    /// menu entered again, so it is observed as no menu at all.
    fn normalized(mut self) -> Observation {
        if self.menu_id.is_none() {
            self.menu = None;
        }
        self
    }
}

/// The counts a pick is checked against, read from the snapshot of the current
/// incarnation: the party's size and the active battler's moves.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Counts {
    party: Option<usize>,
    moves: Option<usize>,
}

/// The newest snapshot, as the preload published it, with the menu incarnation
/// it was published under.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Snapshot {
    /// Counts every accepted publish, across runs: a reader remembers the last
    /// one it copied and asks only for newer ones.
    pub seq: u64,
    /// The menu incarnation the game was in when it published.
    pub token: u64,
    /// The game's frame counter at publish time.
    pub frame: u64,
    /// The game's observation at publish time (battle, menu, battler).
    pub observation: Observation,
    /// The snapshot's JSON, as published.
    pub json: Vec<u8>,
    at: Instant,
}

/// A pick the game has not taken yet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Pending {
    action: Action,
    token: u64,
    /// The game frame when the pick was accepted: its TTL counts from here.
    since_frame: u64,
}

/// The channel's state. One instance is shared process-wide ([`shared`]); tests
/// make their own.
#[derive(Debug)]
pub struct Channel {
    seq: u64,
    /// The current incarnation's token. Monotonic: never reset, so a token is
    /// never valid twice.
    token: u64,
    /// The last observation; `None` before the first one of a run.
    current: Option<Observation>,
    counts: Counts,
    snapshot: Option<Snapshot>,
    /// The newest frame the game reported (a publish or a take).
    game_frame: u64,
    pending: Option<Pending>,
    /// The host's requests to the game (`request.rs`): at most one, and the id
    /// its answer must name.
    requests: Requests,
}

impl Default for Channel {
    fn default() -> Self {
        Self::new()
    }
}

impl Channel {
    pub const fn new() -> Channel {
        Channel {
            seq: 0,
            token: 0,
            current: None,
            counts: Counts {
                party: None,
                moves: None,
            },
            snapshot: None,
            game_frame: 0,
            pending: None,
            requests: Requests::new(),
        }
    }

    /// The current incarnation's token (0 before the game observed anything).
    pub fn token(&self) -> u64 {
        self.token
    }

    /// Stores the game's snapshot, observed as `observation` at `frame`. `json`
    /// must be one JSON object of at most [`MAX_SNAPSHOT_BYTES`]. Returns the new
    /// sequence number.
    pub fn publish(
        &mut self,
        protocol: i64,
        json: &[u8],
        frame: u64,
        observation: Observation,
        now: Instant,
    ) -> Result<u64, Refusal> {
        if protocol != i64::from(PROTOCOL) {
            return Err(Refusal::Protocol);
        }
        // The parse runs before the lock is taken by the caller (`shared`), so a
        // 256 KiB object never holds up a pick.
        let observation = observation.normalized();
        let counts = parse_counts(json, observation.battler)?;
        self.observe(observation.clone(), frame);
        self.counts = counts;
        self.seq += 1;
        self.snapshot = Some(Snapshot {
            seq: self.seq,
            token: self.token,
            frame,
            observation,
            json: json.to_vec(),
            at: now,
        });
        Ok(self.seq)
    }

    /// The newest snapshot, whatever its sequence. Its token is the menu
    /// incarnation it was published under: compare it with [`Channel::token`].
    pub fn latest(&self) -> Option<&Snapshot> {
        self.snapshot.as_ref()
    }

    /// Accepts a pick the panel made in the menu incarnation it names. The pick
    /// is refused unless its token is the current one and its battle, battler and
    /// menu are the current observation's. A later accepted pick replaces an
    /// earlier pending one.
    pub fn submit(&mut self, pick: &Pick, now: Instant) -> Result<(), Refusal> {
        let snapshot = self.snapshot.as_ref().ok_or(Refusal::NoSnapshot)?;
        if now.saturating_duration_since(snapshot.at) > SNAPSHOT_FRESH {
            return Err(Refusal::Stale);
        }
        if pick.token != self.token {
            return Err(Refusal::IncarnationChanged);
        }
        let current = self.current.as_ref().ok_or(Refusal::NoBattle)?;
        let battle_id = current.battle_id.ok_or(Refusal::NoBattle)?;
        if battle_id != pick.battle_id {
            return Err(Refusal::BattleChanged);
        }
        if current.menu.as_deref() != Some(pick.menu.as_str()) {
            return Err(Refusal::MenuChanged);
        }
        if current.battler != pick.battler {
            return Err(Refusal::BattlerChanged);
        }
        let menu = pick.menu.as_str();
        if !pick.action.kind.accepts_menu(menu) {
            return Err(Refusal::WrongMenu);
        }
        if !pick.action.kind.index_range().contains(&pick.action.index) {
            return Err(Refusal::BadIndex);
        }
        let limit = match pick.action.kind {
            Kind::Fight => self.counts.moves,
            Kind::Switch => self.counts.party,
            Kind::Action | Kind::Back => None,
        };
        if let Some(count) = limit {
            if pick.action.index as usize >= count {
                return Err(Refusal::BadIndex);
            }
        } else if matches!(pick.action.kind, Kind::Fight | Kind::Switch) {
            // The snapshot does not say how many there are: refuse, do not guess.
            return Err(Refusal::BadIndex);
        }
        self.pending = Some(Pending {
            action: pick.action,
            token: self.token,
            since_frame: self.game_frame,
        });
        Ok(())
    }

    /// Called by the game each frame, on its own thread, with its observation.
    /// Returns the pending pick if it still belongs to the current incarnation and
    /// has not expired; a pick is forgotten once it is returned, or once it is found
    /// stale.
    pub fn take(&mut self, frame: u64, observation: Observation) -> Option<Action> {
        self.observe(observation.normalized(), frame);
        let pending = self.pending?;
        self.pending = None;
        if pending.token != self.token {
            return None;
        }
        if self.game_frame.saturating_sub(pending.since_frame) > ACTION_TTL_FRAMES {
            return None;
        }
        let menu = self.current.as_ref().and_then(|o| o.menu.as_deref())?;
        pending
            .action
            .kind
            .accepts_menu(menu)
            .then_some(pending.action)
    }

    /// Forgets the snapshot, any pick and any request: a new run must inherit
    /// none of them. The sequence, the token and the request ids keep counting,
    /// so an old token or id is never valid again.
    pub fn clear(&mut self) {
        self.snapshot = None;
        self.pending = None;
        self.current = None;
        self.counts = Counts::default();
        self.game_frame = 0;
        self.requests.clear();
    }

    /// Queues one request for the game (`request.rs`): the host asks the game to
    /// do something through its own routine, and the answer names the returned
    /// id. Refused while another is queued or taken, before the preload took one
    /// at all, and for a code outside `1..=request::MAX`.
    pub fn request(&mut self, request: u32, arg: i32, now: Instant) -> Result<u64, RequestRefusal> {
        self.requests.request(request, arg, now)
    }

    /// How the latest request stands: queued or taken (pending), answered with a
    /// code, or unknown because a newer one replaced it (or a new run began).
    pub fn request_result(&mut self, id: u64, now: Instant) -> Status {
        self.requests.result(id, now)
    }

    /// The game takes the queued request, once. Every call also registers the
    /// game as having a request taker in this run.
    pub fn take_request(&mut self, now: Instant) -> Option<PendingRequest> {
        self.requests.take(now)
    }

    /// The game's answer for `id`: `false` for a stale id, one already answered
    /// or expired, and for a code only the core may give.
    pub fn answer_request(&mut self, id: u64, code: i32, now: Instant) -> bool {
        self.requests.answer(id, code, now)
    }

    /// Records the game's observation: a change of it is a new incarnation, and a
    /// pending pick of another incarnation is dropped.
    fn observe(&mut self, observation: Observation, frame: u64) {
        self.game_frame = self.game_frame.max(frame);
        if self.current.as_ref() != Some(&observation) {
            self.token += 1;
            self.current = Some(observation);
            self.counts = Counts::default();
        }
        if self.pending.is_some_and(|p| p.token != self.token) {
            self.pending = None;
        }
    }
}

/// The process-wide channel: the game's Ruby and the host's C-ABI both reach it.
static SHARED: Mutex<Channel> = Mutex::new(Channel::new());

/// The lock on the process-wide channel. Poisoning is ignored: the state is
/// plain data that every method leaves whole.
pub fn shared() -> std::sync::MutexGuard<'static, Channel> {
    SHARED.lock().unwrap_or_else(|poison| poison.into_inner())
}

/// Checks a snapshot's JSON and reads the two counts picks are checked against:
/// the party's size and the moves of the battler the menu is for (`battler`, the
/// battle's index, the `index` of an entry in `battle.player`). Anything that is
/// not a JSON object is refused.
fn parse_counts(json: &[u8], battler: Option<i64>) -> Result<Counts, Refusal> {
    if json.is_empty() {
        return Err(Refusal::Empty);
    }
    if json.len() > MAX_SNAPSHOT_BYTES {
        return Err(Refusal::TooLarge);
    }
    let value: serde_json::Value =
        serde_json::from_slice(json).map_err(|_| Refusal::NotAnObject)?;
    let object = value.as_object().ok_or(Refusal::NotAnObject)?;
    let party = object
        .get("party")
        .and_then(serde_json::Value::as_array)
        .map(Vec::len);
    let moves = battler.and_then(|wanted| {
        object
            .get("battle")?
            .get("player")?
            .as_array()?
            .iter()
            .find(|b| b.get("index").and_then(serde_json::Value::as_i64) == Some(wanted))?
            .get("moves")?
            .as_array()
            .map(Vec::len)
    });
    Ok(Counts { party, moves })
}

#[cfg(test)]
mod tests;
