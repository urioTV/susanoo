//! The PokeDaisy channel: a versioned, typed and bounded transport between a
//! game's Ruby preload and the host that shows the PC companion.
//!
//! It replaces the heap mailbox PokeDaisy's preload writes today (a magic
//! string the host scans the core's memory for): the preload hands its
//! snapshot over with a call, and takes the companion's picks back with a call.
//! Nothing here scans memory, evaluates Ruby or touches the game's objects.
//!
//! Three rules keep it safe:
//!
//! - **Bounded.** One snapshot is kept (the newest); it is at most
//!   [`MAX_SNAPSHOT_BYTES`] of JSON. One pick is pending at most. Nothing grows.
//! - **Fresh.** A snapshot older than [`SNAPSHOT_FRESH`] (wall clock) refuses a
//!   pick: the game has stopped publishing, so the panel's picture is not
//!   trusted. A pick expires after [`ACTION_TTL_FRAMES`] game frames, measured
//!   by the game's own frame counter, so a paused game keeps it as the game
//!   would.
//! - **Typed and checked against context.** A pick is a [`Action`] — `action`,
//!   `fight`, `switch` or `back` with an index — never a line of Ruby. It is
//!   accepted only against the battle and the menu the panel was shown
//!   ([`Channel::submit`]), and consumed only if the game is still in that
//!   battle and that menu ([`Channel::take`]). Any other state drops it.
//!
//! This module is plain Rust: no magnus, no Ruby. The Ruby glue is
//! `channel_ruby.rs`, the C-ABI for a wrapper is `abi.rs`; both call the same
//! [`Channel`] behind one mutex, which holds no Ruby and never waits on the game.

use std::sync::Mutex;
use std::time::{Duration, Instant};

/// The protocol version of this channel. The preload checks it before using the
/// channel; a different number means the preload falls back to its old path.
pub const PROTOCOL: u32 = 1;

/// The largest snapshot JSON the channel keeps (PokeDaisy's own mailbox size).
pub const MAX_SNAPSHOT_BYTES: usize = 256 * 1024;

/// How old the newest snapshot may be before a pick is refused.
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

    /// The C-ABI's code for this kind (the inverse of [`Kind::from_code`]).
    pub fn code(self) -> u32 {
        match self {
            Kind::Action => 0,
            Kind::Fight => 1,
            Kind::Switch => 2,
            Kind::Back => 3,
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

/// One typed pick.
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
    /// The newest snapshot shows no battle.
    NoBattle,
    /// The battle the panel was shown is not the one the game is in.
    BattleChanged,
    /// The menu the panel was shown is not the one the game is in.
    MenuChanged,
    /// The menu is known but does not take this kind of pick.
    WrongMenu,
    /// The index is outside the kind's range, or past the active battler's moves
    /// or the party.
    BadIndex,
}

/// What the parts of a snapshot the channel checks picks against say.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Counts {
    party: Option<usize>,
    moves: Option<usize>,
}

/// The newest snapshot, as the preload published it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snapshot {
    /// Counts every accepted publish, across runs: a reader remembers the last
    /// one it copied and asks only for newer ones.
    pub seq: u64,
    /// The game's frame counter at publish time.
    pub frame: u64,
    /// The battle the game is in (the preload's id for it), if any.
    pub battle_id: Option<i64>,
    /// The menu the game waits in (`command`, `fight`, `party`, `bag`), if any.
    pub menu: Option<String>,
    /// The snapshot's JSON, as published.
    pub json: Vec<u8>,
    counts: Counts,
    at: Instant,
}

/// A pick the game has not taken yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Pending {
    action: Action,
    battle_id: i64,
    /// The game frame when the pick was accepted: its TTL counts from here.
    since_frame: u64,
}

/// The channel's state. One instance is shared process-wide ([`shared`]); tests
/// make their own.
#[derive(Debug)]
pub struct Channel {
    seq: u64,
    snapshot: Option<Snapshot>,
    /// The newest frame the game reported (a publish or a take).
    game_frame: u64,
    pending: Option<Pending>,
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
            snapshot: None,
            game_frame: 0,
            pending: None,
        }
    }

    /// Stores the game's snapshot. `json` must be one JSON object of at most
    /// [`MAX_SNAPSHOT_BYTES`]; the preload's `frame`, `battle_id` and `menu` are
    /// passed typed, so the channel never has to read the game's state. Returns
    /// the new sequence number.
    pub fn publish(
        &mut self,
        protocol: i64,
        json: &[u8],
        frame: u64,
        battle_id: Option<i64>,
        menu: Option<String>,
        now: Instant,
    ) -> Result<u64, Refusal> {
        if protocol != i64::from(PROTOCOL) {
            return Err(Refusal::Protocol);
        }
        // The parse runs before the lock is taken by the caller (`shared`), so
        // a 256 KiB object never holds up a pick.
        let counts = parse_counts(json)?;
        self.seq += 1;
        self.game_frame = self.game_frame.max(frame);
        self.snapshot = Some(Snapshot {
            seq: self.seq,
            frame,
            battle_id,
            menu,
            json: json.to_vec(),
            counts,
            at: now,
        });
        Ok(self.seq)
    }

    /// The newest snapshot, if it is newer than `after` (a sequence number the
    /// reader already has). `None` when there is no snapshot or none newer.
    pub fn newer_than(&self, after: u64) -> Option<&Snapshot> {
        self.snapshot.as_ref().filter(|s| s.seq > after)
    }

    /// The newest snapshot, whatever its sequence.
    pub fn latest(&self) -> Option<&Snapshot> {
        self.snapshot.as_ref()
    }

    /// Accepts a pick the panel made in the battle and menu it was shown
    /// (`expect_battle`, `expect_menu`, both from the snapshot the panel read).
    /// A later pick replaces an earlier one that is still pending.
    pub fn submit(
        &mut self,
        action: Action,
        expect_battle: i64,
        expect_menu: Option<&str>,
        now: Instant,
    ) -> Result<(), Refusal> {
        let snapshot = self.snapshot.as_ref().ok_or(Refusal::NoSnapshot)?;
        if now.saturating_duration_since(snapshot.at) > SNAPSHOT_FRESH {
            return Err(Refusal::Stale);
        }
        let battle_id = snapshot.battle_id.ok_or(Refusal::NoBattle)?;
        if battle_id != expect_battle {
            return Err(Refusal::BattleChanged);
        }
        if snapshot.menu.as_deref() != expect_menu {
            return Err(Refusal::MenuChanged);
        }
        let menu = snapshot.menu.as_deref().ok_or(Refusal::WrongMenu)?;
        if !action.kind.accepts_menu(menu) {
            return Err(Refusal::WrongMenu);
        }
        if !action.kind.index_range().contains(&action.index) {
            return Err(Refusal::BadIndex);
        }
        let limit = match action.kind {
            Kind::Fight => snapshot.counts.moves,
            Kind::Switch => snapshot.counts.party,
            Kind::Action | Kind::Back => None,
        };
        if limit.is_some_and(|count| action.index as usize >= count) {
            return Err(Refusal::BadIndex);
        }
        self.pending = Some(Pending {
            action,
            battle_id,
            since_frame: self.game_frame,
        });
        Ok(())
    }

    /// Called by the game each frame, on its own thread, with its frame counter,
    /// its battle's id and its menu (`None` between menus). Returns the pick if
    /// it is still good, and forgets it either way once it is used or refused.
    ///
    /// A pick is dropped when the battle is not the one it was made for, when it
    /// is older than [`ACTION_TTL_FRAMES`], or when the menu now is one it does
    /// not answer. Between menus (`None`) it waits, up to its TTL.
    pub fn take(
        &mut self,
        frame: u64,
        battle_id: Option<i64>,
        menu: Option<&str>,
    ) -> Option<Action> {
        self.game_frame = self.game_frame.max(frame);
        let pending = self.pending?;
        if battle_id != Some(pending.battle_id) {
            self.pending = None;
            return None;
        }
        if frame.saturating_sub(pending.since_frame) > ACTION_TTL_FRAMES {
            self.pending = None;
            return None;
        }
        match menu {
            None => None,
            Some(menu) if pending.action.kind.accepts_menu(menu) => {
                self.pending = None;
                Some(pending.action)
            }
            Some(_) => {
                self.pending = None;
                None
            }
        }
    }

    /// Forgets the snapshot and any pick: a new run must inherit neither. The
    /// sequence keeps counting, so a reader's last sequence stays valid.
    pub fn clear(&mut self) {
        self.snapshot = None;
        self.pending = None;
        self.game_frame = 0;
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
/// the party's size and the active battler's moves (the battler the fight menu
/// is for, `menuBattler`). Anything not a JSON object is refused.
fn parse_counts(json: &[u8]) -> Result<Counts, Refusal> {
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
    let battle = object.get("battle").and_then(serde_json::Value::as_object);
    let moves = battle.and_then(|battle| {
        let wanted = battle.get("menuBattler")?.as_i64()?;
        battle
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
