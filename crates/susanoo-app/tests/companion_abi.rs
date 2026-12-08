//! The PokeDaisy channel's C-ABI (`companion/abi.rs`), against the process-wide
//! channel the game's Ruby publishes to. The channel is one global, so this file
//! holds one test and runs its steps in order; the Ruby glue has its own file
//! (`companion_channel_vm.rs`), since a process holds one VM.

use std::time::Instant;

use susanoo::companion::abi::{
    BAD_ARGUMENT, BAD_CODE, READ_COPIED, READ_NONE, READ_TOO_SMALL, READ_UNCHANGED,
    SUBMIT_ACCEPTED, SusanooCompanionPick, SusanooCompanionSnapshot, refusal_code,
    susanoo_companion_protocol, susanoo_companion_read, susanoo_companion_submit,
};
use susanoo::companion::channel::{self, Observation, Refusal};

/// A snapshot in the preload's shape: party of 2; battler 0 with two moves.
const SNAPSHOT: &[u8] = br#"{"v":9,"frame":42,"party":[{},{}],"battle":{"menu":"fight","menuBattler":0,"player":[{"index":0,"moves":[{"name":"A"},{"name":"B"}]}]}}"#;

fn observation(
    battle: Option<i64>,
    menu_id: Option<u64>,
    menu: Option<&str>,
    battler: Option<i64>,
) -> Observation {
    Observation {
        battle_id: battle,
        menu_id,
        menu: menu.map(str::to_string),
        battler,
    }
}

/// The game publishes through the same channel the Ruby glue uses.
fn game_publishes(json: &[u8], frame: u64, observed: Observation) -> u64 {
    let now = Instant::now();
    channel::shared()
        .publish(i64::from(channel::PROTOCOL), json, frame, observed, now)
        .expect("published")
}

fn empty_header() -> SusanooCompanionSnapshot {
    SusanooCompanionSnapshot {
        seq: 0,
        token: 0,
        battle_id: 0,
        len: 0,
        battler: -1,
        has_battle: 0,
        menu: 0,
    }
}

fn read(after: u64, buf: &mut [u8], out: &mut SusanooCompanionSnapshot) -> i32 {
    let ptr = if buf.is_empty() {
        std::ptr::null_mut()
    } else {
        buf.as_mut_ptr()
    };
    // SAFETY: `ptr` is null only for cap 0; `out` is a valid local.
    unsafe { susanoo_companion_read(after, ptr, buf.len(), out) }
}

fn submit(pick: &SusanooCompanionPick) -> i32 {
    // SAFETY: `pick` is a valid reference for the call.
    unsafe { susanoo_companion_submit(pick) }
}

/// A pick the panel makes on a read's context: the fight menu, move `index`.
fn fight_pick(header: &SusanooCompanionSnapshot, index: i32) -> SusanooCompanionPick {
    SusanooCompanionPick {
        kind: 1,
        index,
        battler: header.battler,
        menu: header.menu,
        battle_id: header.battle_id,
        token: header.token,
    }
}

#[test]
fn the_c_abi_reads_the_snapshot_with_its_context_and_submits_tokened_picks() {
    assert_eq!(susanoo_companion_protocol(), channel::PROTOCOL);
    assert_eq!(std::mem::size_of::<SusanooCompanionPick>(), 32);
    assert_eq!(std::mem::size_of::<SusanooCompanionSnapshot>(), 48);

    // Nothing published yet: nothing is written.
    let mut buf = [0u8; 8];
    let mut header = empty_header();
    assert_eq!(read(0, &mut buf, &mut header), READ_NONE);
    assert_eq!(header, empty_header());

    game_publishes(
        SNAPSHOT,
        42,
        observation(Some(7), Some(3), Some("fight"), Some(0)),
    );
    let token = channel::shared().token();

    // Too small: the context and the size come back, nothing is copied.
    assert_eq!(read(0, &mut buf, &mut header), READ_TOO_SMALL);
    assert_eq!(header.len, SNAPSHOT.len());
    assert_eq!(buf, [0u8; 8], "nothing was copied");

    // A size query: a null buffer with capacity 0.
    let mut size_only = empty_header();
    // SAFETY: `size_only` is a valid local; a null buffer is allowed with capacity 0.
    let code = unsafe { susanoo_companion_read(0, std::ptr::null_mut(), 0, &mut size_only) };
    assert_eq!((code, size_only.len), (READ_TOO_SMALL, SNAPSHOT.len()));

    // Big enough: the bytes and their context, as one read.
    let mut big = vec![0u8; SNAPSHOT.len() + 16];
    assert_eq!(read(0, &mut big, &mut header), READ_COPIED);
    assert_eq!(&big[..header.len], SNAPSHOT);
    assert_eq!(
        header,
        SusanooCompanionSnapshot {
            seq: 1,
            token,
            battle_id: 7,
            len: SNAPSHOT.len(),
            battler: 0,
            has_battle: 1,
            menu: 2,
        }
    );

    // The reader already has sequence 1: nothing newer, and nothing written.
    let mut untouched = SusanooCompanionSnapshot {
        seq: 99,
        ..empty_header()
    };
    assert_eq!(read(1, &mut big, &mut untouched), READ_UNCHANGED);
    assert_eq!(untouched.seq, 99);

    // Bad arguments are reported, never dereferenced.
    // SAFETY: a null `out` is what this checks; nothing is written through it.
    let code = unsafe { susanoo_companion_read(0, buf.as_mut_ptr(), 8, std::ptr::null_mut()) };
    assert_eq!(code, BAD_ARGUMENT);
    // SAFETY: a null buffer with capacity > 0 is refused before any write.
    let code = unsafe { susanoo_companion_read(0, std::ptr::null_mut(), 8, &mut header) };
    assert_eq!(code, BAD_ARGUMENT);
    // SAFETY: a null pick is what this checks; it is refused before any read.
    assert_eq!(
        unsafe { susanoo_companion_submit(std::ptr::null()) },
        BAD_ARGUMENT
    );

    // Codes the protocol does not have.
    let mut bad = fight_pick(&header, 1);
    bad.kind = 9;
    assert_eq!(submit(&bad), BAD_CODE);
    let mut bad = fight_pick(&header, 1);
    bad.menu = 0;
    assert_eq!(submit(&bad), BAD_CODE, "a pick always names a menu");
    bad.menu = 9;
    assert_eq!(submit(&bad), BAD_CODE);
    let mut bad = fight_pick(&header, 1);
    bad.battler = -2;
    assert_eq!(submit(&bad), BAD_CODE);

    // A pick checked against the read's context: the wrong battler, token and battle.
    let mut other_battler = fight_pick(&header, 1);
    other_battler.battler = 2;
    assert_eq!(
        submit(&other_battler),
        refusal_code(Refusal::BattlerChanged)
    );
    let mut other_battle = fight_pick(&header, 1);
    other_battle.battle_id = 8;
    assert_eq!(submit(&other_battle), refusal_code(Refusal::BattleChanged));
    let mut stale_token = fight_pick(&header, 1);
    stale_token.token = token + 100;
    assert_eq!(
        submit(&stale_token),
        refusal_code(Refusal::IncarnationChanged)
    );
    assert_eq!(refusal_code(Refusal::IncarnationChanged), -31);
    assert_eq!(refusal_code(Refusal::BattlerChanged), -32);
    assert_eq!(
        submit(&fight_pick(&header, 2)),
        refusal_code(Refusal::BadIndex),
        "two moves"
    );
    let mut wrong_menu = fight_pick(&header, 1);
    wrong_menu.kind = 0; // an action in the fight menu
    assert_eq!(submit(&wrong_menu), refusal_code(Refusal::WrongMenu));
    assert_eq!(submit(&fight_pick(&header, 1)), SUBMIT_ACCEPTED);

    // The game takes exactly that pick, once, in its menu (the Ruby side's path).
    assert_eq!(
        channel::shared().take(43, observation(Some(7), Some(3), Some("fight"), Some(0))),
        Some(channel::Action {
            kind: channel::Kind::Fight,
            index: 1
        })
    );
    assert_eq!(
        channel::shared().take(44, observation(Some(7), Some(3), Some("fight"), Some(0))),
        None
    );

    // Async: the host read the fight menu's snapshot; the game leaves it, enters the
    // command menu of the next turn and publishes. The old read's pick is refused;
    // the next read's pick is accepted.
    let old = header;
    game_publishes(SNAPSHOT, 50, observation(Some(7), Some(3), None, None));
    game_publishes(
        SNAPSHOT,
        60,
        observation(Some(7), Some(4), Some("command"), Some(0)),
    );
    assert_eq!(
        submit(&fight_pick(&old, 1)),
        refusal_code(Refusal::IncarnationChanged)
    );
    let mut next = empty_header();
    assert_eq!(read(old.seq, &mut big, &mut next), READ_COPIED);
    assert_eq!(next.menu, 1, "the command menu");
    assert!(next.token > old.token);
    let command_pick = SusanooCompanionPick {
        kind: 0,
        index: 0,
        ..fight_pick(&next, 0)
    };
    assert_eq!(submit(&command_pick), SUBMIT_ACCEPTED);

    // A snapshot with no battle refuses picks; a new run forgets everything.
    game_publishes(br#"{"party":[]}"#, 70, observation(None, None, None, None));
    let mut none = empty_header();
    assert_eq!(read(0, &mut big, &mut none), READ_COPIED);
    assert_eq!(none.has_battle, 0);
    assert_eq!(none.battler, -1);
    channel::shared().clear();
    assert_eq!(read(0, &mut big, &mut none), READ_NONE);
    assert_eq!(submit(&command_pick), refusal_code(Refusal::NoSnapshot));
    assert_eq!(refusal_code(Refusal::NoSnapshot), -20);
}
