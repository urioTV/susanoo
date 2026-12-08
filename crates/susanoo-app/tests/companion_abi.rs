//! The PokeDaisy channel's C-ABI (`companion/abi.rs`), against the process-wide
//! channel the game's Ruby publishes to. The channel is one global, so this
//! file holds one test and runs its steps in order; the Ruby glue has its own
//! file (`companion_channel_vm.rs`), since a process holds one VM.

use std::time::Instant;

use susanoo::companion::abi::{
    BAD_ARGUMENT, BAD_CODE, CONTEXT_NONE, READ_COPIED, READ_NONE, READ_TOO_SMALL, READ_UNCHANGED,
    SUBMIT_ACCEPTED, SusanooCompanionContext, SusanooCompanionPick, refusal_code,
    susanoo_companion_context, susanoo_companion_protocol, susanoo_companion_read,
    susanoo_companion_submit,
};
use susanoo::companion::channel::{self, Action, Kind, Refusal};

const SNAPSHOT: &[u8] = br#"{"v":9,"frame":42,"party":[{},{}],"battle":{"menuBattler":0,"menu":"fight","player":[{"index":0,"moves":[{"name":"A"},{"name":"B"}]}]}}"#;

fn pick(kind: u32, index: i32, battle_id: i64, menu: u32) -> SusanooCompanionPick {
    SusanooCompanionPick {
        kind,
        index,
        battle_id,
        menu,
    }
}

fn read(after: u64, buf: &mut [u8]) -> (i32, usize, u64) {
    let mut len = 0usize;
    let mut seq = 0u64;
    let ptr = if buf.is_empty() {
        std::ptr::null_mut()
    } else {
        buf.as_mut_ptr()
    };
    // SAFETY: `ptr` is null only for cap 0; `len` and `seq` are valid locals.
    let code = unsafe { susanoo_companion_read(after, ptr, buf.len(), &mut len, &mut seq) };
    (code, len, seq)
}

fn submit(pick: &SusanooCompanionPick) -> i32 {
    // SAFETY: `pick` is a valid reference for the call.
    unsafe { susanoo_companion_submit(pick) }
}

#[test]
fn the_c_abi_reads_the_snapshot_and_submits_typed_picks() {
    assert_eq!(susanoo_companion_protocol(), channel::PROTOCOL);

    // Nothing published yet.
    let mut buf = [0u8; 8];
    assert_eq!(read(0, &mut buf), (READ_NONE, 0, 0));

    // The game's side (what the Ruby glue does) publishes through the same channel.
    channel::shared()
        .publish(
            1,
            SNAPSHOT,
            42,
            Some(7),
            Some("fight".to_string()),
            Instant::now(),
        )
        .expect("published");

    // The host learns the context a pick must name: the battle and the menu.
    let mut context = SusanooCompanionContext {
        seq: 0,
        battle_id: 0,
        has_battle: 0,
        menu: 0,
    };
    // SAFETY: `context` is a valid, writable local.
    assert_eq!(unsafe { susanoo_companion_context(&mut context) }, 0);
    assert_eq!(
        context,
        SusanooCompanionContext {
            seq: 1,
            battle_id: 7,
            has_battle: 1,
            menu: 2
        }
    );
    assert_eq!(std::mem::size_of::<SusanooCompanionPick>(), 24);
    assert_eq!(std::mem::size_of::<SusanooCompanionContext>(), 24);

    // Caller-owned buffer: too small reports the size and copies nothing.
    let (code, len, seq) = read(0, &mut buf);
    assert_eq!((code, len, seq), (READ_TOO_SMALL, SNAPSHOT.len(), 0));
    assert_eq!(buf, [0u8; 8], "nothing was copied");

    // A size query: a null buffer with capacity 0.
    let mut needed = 0usize;
    // SAFETY: `needed` is a valid local; a null buffer is allowed with capacity 0.
    let code = unsafe {
        susanoo_companion_read(
            0,
            std::ptr::null_mut(),
            0,
            &mut needed,
            std::ptr::null_mut(),
        )
    };
    assert_eq!((code, needed), (READ_TOO_SMALL, SNAPSHOT.len()));

    // Big enough: the bytes as published, with their sequence.
    let mut big = vec![0u8; SNAPSHOT.len() + 16];
    let (code, len, seq) = read(0, &mut big);
    assert_eq!((code, len, seq), (READ_COPIED, SNAPSHOT.len(), 1));
    assert_eq!(&big[..len], SNAPSHOT);

    // The reader already has sequence 1: nothing newer.
    assert_eq!(read(1, &mut big).0, READ_UNCHANGED);

    // Bad arguments are reported, never dereferenced.
    let mut len_out = 0usize;
    // SAFETY: a null `out_len` is what this checks; nothing is written through it.
    let code = unsafe {
        susanoo_companion_read(
            0,
            buf.as_mut_ptr(),
            8,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    assert_eq!(code, BAD_ARGUMENT);
    // SAFETY: a null buffer with capacity > 0 is refused before any write.
    let code = unsafe {
        susanoo_companion_read(
            0,
            std::ptr::null_mut(),
            8,
            &mut len_out,
            std::ptr::null_mut(),
        )
    };
    assert_eq!(code, BAD_ARGUMENT);
    // SAFETY: a null pick is what this checks; it is refused before any read.
    assert_eq!(
        unsafe { susanoo_companion_submit(std::ptr::null()) },
        BAD_ARGUMENT
    );

    // Codes the protocol does not have.
    assert_eq!(submit(&pick(9, 0, 7, 2)), BAD_CODE);
    assert_eq!(submit(&pick(1, 0, 7, 9)), BAD_CODE);

    // Picks are checked against the snapshot the panel read.
    assert_eq!(
        submit(&pick(1, 1, 8, 2)),
        refusal_code(Refusal::BattleChanged)
    );
    assert_eq!(
        submit(&pick(1, 1, 7, 1)),
        refusal_code(Refusal::MenuChanged)
    );
    assert_eq!(submit(&pick(0, 0, 7, 2)), refusal_code(Refusal::WrongMenu));
    assert_eq!(
        submit(&pick(1, 2, 7, 2)),
        refusal_code(Refusal::BadIndex),
        "two moves"
    );
    assert_eq!(
        submit(&pick(2, 2, 7, 2)),
        refusal_code(Refusal::WrongMenu),
        "a switch is not picked from the fight menu"
    );
    assert_eq!(submit(&pick(1, 1, 7, 2)), SUBMIT_ACCEPTED);

    // The Ruby side then takes exactly that pick, once, in its menu.
    assert_eq!(
        channel::shared().take(43, Some(7), Some("fight")),
        Some(Action {
            kind: Kind::Fight,
            index: 1
        })
    );
    assert_eq!(channel::shared().take(44, Some(7), Some("fight")), None);

    // A snapshot with no battle refuses picks.
    channel::shared()
        .publish(1, br#"{"party":[]}"#, 50, None, None, Instant::now())
        .expect("published");
    assert_eq!(submit(&pick(0, 0, 7, 1)), refusal_code(Refusal::NoBattle));
    assert_eq!(refusal_code(Refusal::NoSnapshot), -20);

    // A new run forgets the snapshot; the reader's old sequence is not reused.
    channel::shared().clear();
    assert_eq!(read(0, &mut big).0, READ_NONE);
    // SAFETY: `context` is a valid, writable local.
    assert_eq!(
        unsafe { susanoo_companion_context(&mut context) },
        CONTEXT_NONE
    );
    assert_eq!(submit(&pick(0, 0, 7, 1)), refusal_code(Refusal::NoSnapshot));
}
