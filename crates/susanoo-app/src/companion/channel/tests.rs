use std::time::{Duration, Instant};

use crate::companion::request::{self, Refusal as RequestRefusal, Status};

use super::*;

/// A snapshot in the shape PokeDaisy's preload publishes (the parts the channel
/// reads): a party of `party` Pokémon and a battle whose player battlers carry
/// the given move counts, by battler index.
fn battle_json(party: usize, battlers: &[(i64, usize)]) -> Vec<u8> {
    let party: Vec<&str> = (0..party).map(|_| "{}").collect();
    let player: Vec<String> = battlers
        .iter()
        .map(|(index, moves)| {
            let moves: Vec<&str> = (0..*moves).map(|_| "{}").collect();
            format!("{{\"index\":{index},\"moves\":[{}]}}", moves.join(","))
        })
        .collect();
    format!(
        "{{\"v\":9,\"frame\":900,\"party\":[{}],\"battle\":{{\"player\":[{}],\"foes\":[]}}}}",
        party.join(","),
        player.join(",")
    )
    .into_bytes()
}

/// The standard snapshot: party of 3; battler 0 with 4 moves, battler 2 with 2.
fn standard_json() -> Vec<u8> {
    battle_json(3, &[(0, 4), (2, 2)])
}

/// An observation in a menu entry: battle 1 unless said otherwise.
fn in_menu(menu_id: u64, menu: &str, battler: i64) -> Observation {
    Observation {
        battle_id: Some(1),
        menu_id: Some(menu_id),
        menu: Some(menu.to_string()),
        battler: Some(battler),
    }
}

/// The battle with no menu open (between menus) after entry `menu_id`.
fn between(menu_id: u64) -> Observation {
    Observation {
        battle_id: Some(1),
        menu_id: Some(menu_id),
        menu: None,
        battler: None,
    }
}

/// The game in no battle at all.
fn no_battle() -> Observation {
    Observation {
        battle_id: None,
        menu_id: None,
        menu: None,
        battler: None,
    }
}

fn publish(
    channel: &mut Channel,
    json: &[u8],
    frame: u64,
    observation: Observation,
    now: Instant,
) -> Result<u64, Refusal> {
    channel.publish(i64::from(PROTOCOL), json, frame, observation, now)
}

/// The pick the panel makes on a snapshot with `token`, for the menu `menu` of
/// battler `battler` in battle 1.
fn pick(kind: Kind, index: i32, token: u64, menu: &str, battler: i64) -> Pick {
    Pick {
        action: Action { kind, index },
        token,
        battle_id: 1,
        battler: Some(battler),
        menu: menu.to_string(),
    }
}

/// The current token, after `observation` is seen at `frame` (a take, which
/// observes without taking anything the test cares about).
fn observe(channel: &mut Channel, frame: u64, observation: Observation) -> u64 {
    channel.take(frame, observation);
    channel.token()
}

#[test]
fn the_codes_and_names_of_the_kinds_are_the_protocol() {
    assert_eq!(Kind::from_code(0), Some(Kind::Action));
    assert_eq!(Kind::from_code(1), Some(Kind::Fight));
    assert_eq!(Kind::from_code(2), Some(Kind::Switch));
    assert_eq!(Kind::from_code(3), Some(Kind::Back));
    assert_eq!(Kind::from_code(4), None);
    let names: Vec<&str> = [Kind::Action, Kind::Fight, Kind::Switch, Kind::Back]
        .iter()
        .map(|k| k.name())
        .collect();
    assert_eq!(names, ["action", "fight", "switch", "back"]);
    assert_eq!(PROTOCOL, 1);
}

#[test]
fn a_snapshot_is_kept_with_its_token_and_numbered() {
    let mut channel = Channel::new();
    let now = Instant::now();
    assert!(channel.latest().is_none());
    let json = br#"{"v":9,"frame":5,"party":[]}"#;
    assert_eq!(
        publish(&mut channel, json, 5, in_menu(1, "command", 0), now),
        Ok(1)
    );
    let snapshot = channel.latest().expect("the snapshot");
    assert_eq!(snapshot.json, json);
    assert_eq!((snapshot.seq, snapshot.frame), (1, 5));
    assert_eq!(
        snapshot.token,
        channel.token(),
        "published under the current incarnation"
    );
    assert_eq!(snapshot.observation, in_menu(1, "command", 0));
    assert_eq!(
        publish(&mut channel, json, 6, in_menu(1, "command", 0), now),
        Ok(2)
    );
}

#[test]
fn a_snapshot_is_refused_on_another_protocol_empty_too_big_or_not_an_object() {
    let mut channel = Channel::new();
    let now = Instant::now();
    let o = in_menu(1, "command", 0);
    assert_eq!(
        channel.publish(2, b"{}", 0, o.clone(), now),
        Err(Refusal::Protocol)
    );
    assert_eq!(
        channel.publish(0, b"{}", 0, o.clone(), now),
        Err(Refusal::Protocol)
    );
    assert_eq!(
        publish(&mut channel, b"", 0, o.clone(), now),
        Err(Refusal::Empty)
    );
    assert_eq!(
        publish(&mut channel, b"[1,2]", 0, o.clone(), now),
        Err(Refusal::NotAnObject)
    );
    assert_eq!(
        publish(&mut channel, b"\"text\"", 0, o.clone(), now),
        Err(Refusal::NotAnObject)
    );
    assert_eq!(
        publish(&mut channel, b"{\"broken\":", 0, o.clone(), now),
        Err(Refusal::NotAnObject)
    );
    assert!(
        channel.latest().is_none(),
        "a refused snapshot leaves nothing behind"
    );

    let mut big = br#"{"pad":""#.to_vec();
    big.resize(MAX_SNAPSHOT_BYTES - 2, b'x');
    big.extend_from_slice(b"\"}");
    assert_eq!(big.len(), MAX_SNAPSHOT_BYTES);
    assert!(
        publish(&mut channel, &big, 0, o.clone(), now).is_ok(),
        "exactly the bound is kept"
    );
    big.push(b' ');
    assert_eq!(
        publish(&mut channel, &big, 0, o, now),
        Err(Refusal::TooLarge)
    );
    assert_eq!(
        channel.latest().map(|s| s.seq),
        Some(1),
        "the previous snapshot stays"
    );
}

#[test]
fn a_pick_is_taken_once_in_the_menu_it_answers() {
    let mut channel = Channel::new();
    let now = Instant::now();
    publish(
        &mut channel,
        &standard_json(),
        100,
        in_menu(1, "command", 0),
        now,
    )
    .unwrap();
    let token = channel.token();
    channel
        .submit(&pick(Kind::Action, 0, token, "command", 0), now)
        .unwrap();
    // The game takes it on its next frame, in the same menu.
    assert_eq!(
        channel.take(101, in_menu(1, "command", 0)),
        Some(Action {
            kind: Kind::Action,
            index: 0
        })
    );
    assert_eq!(
        channel.take(102, in_menu(1, "command", 0)),
        None,
        "taken once"
    );
}

#[test]
fn each_kind_is_answered_in_its_own_menu() {
    let now = Instant::now();
    let cases = [
        (Kind::Action, "command", 3),
        (Kind::Fight, "fight", 3),
        (Kind::Switch, "command", 2),
        (Kind::Switch, "party", 2),
        (Kind::Back, "fight", 0),
    ];
    for (kind, menu, index) in cases {
        let mut channel = Channel::new();
        publish(&mut channel, &standard_json(), 10, in_menu(1, menu, 0), now).unwrap();
        let token = channel.token();
        channel
            .submit(&pick(kind, index, token, menu, 0), now)
            .unwrap();
        assert_eq!(
            channel.take(11, in_menu(1, menu, 0)),
            Some(Action { kind, index }),
            "{kind:?} in {menu}"
        );
    }
}

#[test]
fn repeated_identical_snapshots_keep_the_token_and_the_pick_works() {
    let mut channel = Channel::new();
    let start = Instant::now();
    publish(
        &mut channel,
        &standard_json(),
        100,
        in_menu(1, "fight", 0),
        start,
    )
    .unwrap();
    let token = channel.token();
    for n in 1..=50u64 {
        // Every 15 frames, the same menu, the same battler: an equivalent snapshot.
        let at = start + Duration::from_millis(250 * n);
        publish(
            &mut channel,
            &standard_json(),
            100 + 15 * n,
            in_menu(1, "fight", 0),
            at,
        )
        .unwrap();
        assert_eq!(channel.token(), token, "repeat {n} keeps the incarnation");
        channel.take(100 + 15 * n, in_menu(1, "fight", 0));
    }
    // A pick the user made on an older snapshot of the same incarnation, 300 ms
    // after it was shown, is still accepted: the token is the test, not the seq.
    let user_at = start + Duration::from_millis(250 * 50 + 300);
    channel
        .submit(&pick(Kind::Fight, 1, token, "fight", 0), user_at)
        .expect("same incarnation");
    assert_eq!(
        channel.take(900, in_menu(1, "fight", 0)),
        Some(Action {
            kind: Kind::Fight,
            index: 1
        })
    );
}

#[test]
fn a_pick_on_an_older_snapshot_of_the_same_incarnation_is_not_rejected_for_being_older() {
    let mut channel = Channel::new();
    let start = Instant::now();
    publish(
        &mut channel,
        &standard_json(),
        100,
        in_menu(1, "command", 0),
        start,
    )
    .unwrap();
    let old = channel.latest().unwrap().clone();
    publish(
        &mut channel,
        &standard_json(),
        115,
        in_menu(1, "command", 0),
        start + Duration::from_millis(250),
    )
    .unwrap();
    assert_eq!(channel.latest().unwrap().seq, 2);
    // The host read seq 1 (token t); seq 2 has arrived since. Same incarnation: accepted.
    channel
        .submit(
            &pick(Kind::Action, 0, old.token, "command", 0),
            start + Duration::from_millis(400),
        )
        .expect("the incarnation, not the sequence, decides");
}

#[test]
fn the_same_menu_next_turn_is_a_new_incarnation_and_an_old_pick_is_refused() {
    let mut channel = Channel::new();
    let now = Instant::now();
    publish(
        &mut channel,
        &standard_json(),
        10,
        in_menu(1, "command", 0),
        now,
    )
    .unwrap();
    let turn_one = channel.token();
    // The menu closes, the turn plays out, the command menu opens again.
    observe(&mut channel, 11, between(1));
    publish(
        &mut channel,
        &standard_json(),
        12,
        in_menu(2, "command", 0),
        now,
    )
    .unwrap();
    let turn_two = channel.token();
    assert!(
        turn_two > turn_one,
        "a new turn's menu is a new incarnation"
    );
    assert_eq!(
        channel.submit(&pick(Kind::Action, 0, turn_one, "command", 0), now),
        Err(Refusal::IncarnationChanged),
        "the pick the panel made for turn one"
    );
    channel
        .submit(&pick(Kind::Action, 0, turn_two, "command", 0), now)
        .expect("turn two's own");
}

#[test]
fn a_menu_reentered_without_a_frame_between_is_still_a_new_incarnation() {
    // The same menu, the same battler, entered again before the game observed
    // anything in between: only the entry counter tells them apart.
    let mut channel = Channel::new();
    let now = Instant::now();
    publish(
        &mut channel,
        &standard_json(),
        10,
        in_menu(1, "command", 0),
        now,
    )
    .unwrap();
    let first = channel.token();
    let token = observe(&mut channel, 11, in_menu(2, "command", 0));
    assert!(token > first);
    assert_eq!(
        channel.submit(&pick(Kind::Action, 0, first, "command", 0), now),
        Err(Refusal::IncarnationChanged)
    );
}

#[test]
fn exit_and_reentry_into_the_same_fight_menu_refuses_the_old_pick() {
    let mut channel = Channel::new();
    let now = Instant::now();
    publish(
        &mut channel,
        &standard_json(),
        10,
        in_menu(3, "fight", 0),
        now,
    )
    .unwrap();
    let first = channel.token();
    // The panel's snapshot is read; before the pick lands the player backs out,
    // and fights again: a different menu entry, the same menu name and battler.
    observe(&mut channel, 11, between(3));
    observe(&mut channel, 12, in_menu(4, "fight", 0));
    assert_eq!(
        channel.submit(&pick(Kind::Fight, 0, first, "fight", 0), now),
        Err(Refusal::IncarnationChanged)
    );
}

#[test]
fn switching_battlers_is_a_new_incarnation_even_in_the_same_battle() {
    let mut channel = Channel::new();
    let now = Instant::now();
    publish(
        &mut channel,
        &standard_json(),
        10,
        in_menu(1, "command", 0),
        now,
    )
    .unwrap();
    let battler_zero = channel.token();
    publish(
        &mut channel,
        &standard_json(),
        11,
        in_menu(1, "command", 2),
        now,
    )
    .unwrap();
    assert!(channel.token() > battler_zero);
    assert_eq!(
        channel.submit(&pick(Kind::Action, 0, battler_zero, "command", 0), now),
        Err(Refusal::IncarnationChanged),
        "battler 0's pick does not answer battler 2's menu"
    );
    // The same numbers under a token that is current but names the other battler
    // are refused on the battler, not on the token.
    let current = channel.token();
    assert_eq!(
        channel.submit(&pick(Kind::Action, 0, current, "command", 0), now),
        Err(Refusal::BattlerChanged)
    );
    channel
        .submit(&pick(Kind::Action, 0, current, "command", 2), now)
        .expect("battler 2's own");
}

#[test]
fn a_new_run_never_reuses_an_old_token() {
    let mut channel = Channel::new();
    let now = Instant::now();
    publish(
        &mut channel,
        &standard_json(),
        10,
        in_menu(1, "command", 0),
        now,
    )
    .unwrap();
    let before = channel.token();
    channel.clear();
    // A replayed round in a new run: the same battle id, menu entry and battler.
    publish(
        &mut channel,
        &standard_json(),
        1,
        in_menu(1, "command", 0),
        now,
    )
    .unwrap();
    assert!(channel.token() > before, "tokens keep counting across runs");
    assert_eq!(
        channel.submit(&pick(Kind::Action, 0, before, "command", 0), now),
        Err(Refusal::IncarnationChanged)
    );
}

#[test]
fn a_replayed_menu_in_the_same_run_is_a_new_incarnation() {
    // A new round after the battle's turn was played again (the game re-enters the
    // command menu of the same battler: a new entry counter).
    let mut channel = Channel::new();
    let now = Instant::now();
    publish(
        &mut channel,
        &standard_json(),
        10,
        in_menu(7, "command", 0),
        now,
    )
    .unwrap();
    let round_one = channel.token();
    observe(&mut channel, 20, no_battle());
    publish(
        &mut channel,
        &standard_json(),
        21,
        in_menu(8, "command", 0),
        now,
    )
    .unwrap();
    assert_ne!(channel.token(), round_one);
    assert_eq!(
        channel.submit(&pick(Kind::Action, 0, round_one, "command", 0), now),
        Err(Refusal::IncarnationChanged)
    );
}

#[test]
fn a_pending_pick_is_dropped_when_the_menu_closes_before_the_game_takes_it() {
    let mut channel = Channel::new();
    let now = Instant::now();
    publish(
        &mut channel,
        &standard_json(),
        10,
        in_menu(1, "fight", 0),
        now,
    )
    .unwrap();
    let token = channel.token();
    channel
        .submit(&pick(Kind::Fight, 1, token, "fight", 0), now)
        .unwrap();
    // The menu closes (between menus) before the take: the pick is for a menu that
    // is gone, and must not wait for the next one.
    assert_eq!(channel.take(11, between(1)), None);
    assert_eq!(
        channel.take(12, in_menu(2, "fight", 0)),
        None,
        "nor reach the next fight menu"
    );
}

#[test]
fn a_pick_expires_after_its_frames_not_its_seconds() {
    let mut channel = Channel::new();
    let now = Instant::now();
    publish(
        &mut channel,
        &standard_json(),
        100,
        in_menu(1, "fight", 0),
        now,
    )
    .unwrap();
    let token = channel.token();
    channel
        .submit(&pick(Kind::Fight, 0, token, "fight", 0), now)
        .unwrap();
    assert_eq!(
        channel.take(100 + ACTION_TTL_FRAMES, in_menu(1, "fight", 0)),
        Some(Action {
            kind: Kind::Fight,
            index: 0
        }),
        "exactly on the TTL: still taken"
    );

    channel
        .submit(&pick(Kind::Fight, 0, token, "fight", 0), now)
        .unwrap();
    assert_eq!(
        channel.take(280 + ACTION_TTL_FRAMES + 1, in_menu(1, "fight", 0)),
        None,
        "one frame too late: dropped"
    );
}

#[test]
fn a_later_pick_replaces_a_pending_one() {
    let mut channel = Channel::new();
    let now = Instant::now();
    publish(
        &mut channel,
        &standard_json(),
        1,
        in_menu(1, "command", 0),
        now,
    )
    .unwrap();
    let token = channel.token();
    channel
        .submit(&pick(Kind::Action, 0, token, "command", 0), now)
        .unwrap();
    channel
        .submit(&pick(Kind::Action, 3, token, "command", 0), now)
        .unwrap();
    assert_eq!(
        channel.take(2, in_menu(1, "command", 0)),
        Some(Action {
            kind: Kind::Action,
            index: 3
        })
    );
}

#[test]
fn a_pick_needs_a_snapshot_a_battle_and_the_menu_the_panel_saw() {
    let now = Instant::now();
    let mut channel = Channel::new();
    assert_eq!(
        channel.submit(&pick(Kind::Action, 0, 0, "command", 0), now),
        Err(Refusal::NoSnapshot)
    );

    publish(&mut channel, b"{\"party\":[]}", 1, no_battle(), now).unwrap();
    let token = channel.token();
    assert_eq!(
        channel.submit(&pick(Kind::Action, 0, token, "command", 0), now),
        Err(Refusal::NoBattle)
    );

    publish(
        &mut channel,
        &standard_json(),
        2,
        in_menu(1, "command", 0),
        now,
    )
    .unwrap();
    let token = channel.token();
    let mut wrong_battle = pick(Kind::Action, 0, token, "command", 0);
    wrong_battle.battle_id = 9;
    assert_eq!(
        channel.submit(&wrong_battle, now),
        Err(Refusal::BattleChanged)
    );
    assert_eq!(
        channel.submit(&pick(Kind::Action, 0, token, "fight", 0), now),
        Err(Refusal::MenuChanged)
    );
    let mut no_battler = pick(Kind::Action, 0, token, "command", 0);
    no_battler.battler = None;
    assert_eq!(
        channel.submit(&no_battler, now),
        Err(Refusal::BattlerChanged)
    );
    channel
        .submit(&pick(Kind::Action, 0, token, "command", 0), now)
        .expect("what the panel saw");
}

#[test]
fn a_pick_is_refused_in_a_menu_that_does_not_take_it_or_out_of_range() {
    let now = Instant::now();
    let mut channel = Channel::new();
    publish(
        &mut channel,
        &standard_json(),
        1,
        in_menu(1, "command", 0),
        now,
    )
    .unwrap();
    let token = channel.token();
    assert_eq!(
        channel.submit(&pick(Kind::Fight, 0, token, "command", 0), now),
        Err(Refusal::WrongMenu)
    );
    assert_eq!(
        channel.submit(&pick(Kind::Back, 0, token, "command", 0), now),
        Err(Refusal::WrongMenu)
    );
    assert_eq!(
        channel.submit(&pick(Kind::Action, 4, token, "command", 0), now),
        Err(Refusal::BadIndex)
    );
    assert_eq!(
        channel.submit(&pick(Kind::Action, -1, token, "command", 0), now),
        Err(Refusal::BadIndex)
    );
    assert_eq!(
        channel.submit(&pick(Kind::Switch, 3, token, "command", 0), now),
        Err(Refusal::BadIndex),
        "party has three"
    );
    channel
        .submit(&pick(Kind::Switch, 2, token, "command", 0), now)
        .expect("the last party slot");

    observe(&mut channel, 2, between(1));
    publish(
        &mut channel,
        &standard_json(),
        3,
        in_menu(2, "fight", 0),
        now,
    )
    .unwrap();
    let token = channel.token();
    assert_eq!(
        channel.submit(&pick(Kind::Fight, 4, token, "fight", 0), now),
        Err(Refusal::BadIndex)
    );
    channel
        .submit(&pick(Kind::Fight, 3, token, "fight", 0), now)
        .expect("battler 0 has four moves: index 3 is the last");
}

#[test]
fn the_moves_checked_are_those_of_the_battler_the_menu_is_for() {
    let now = Instant::now();
    let mut channel = Channel::new();
    // Battler 2 has two moves, battler 0 four: the fight menu is for battler 2.
    publish(
        &mut channel,
        &standard_json(),
        1,
        in_menu(1, "fight", 2),
        now,
    )
    .unwrap();
    let token = channel.token();
    assert_eq!(
        channel.submit(&pick(Kind::Fight, 2, token, "fight", 2), now),
        Err(Refusal::BadIndex),
        "battler 2 has two moves"
    );
    channel
        .submit(&pick(Kind::Fight, 1, token, "fight", 2), now)
        .expect("its second move");
}

#[test]
fn counts_missing_from_the_snapshot_refuse_fight_and_switch_rather_than_guessing() {
    let now = Instant::now();
    let mut channel = Channel::new();
    // The battle lists no battler 2: no moves known, so no fight pick.
    publish(
        &mut channel,
        &battle_json(2, &[(0, 4)]),
        1,
        in_menu(1, "fight", 2),
        now,
    )
    .unwrap();
    let token = channel.token();
    assert_eq!(
        channel.submit(&pick(Kind::Fight, 0, token, "fight", 2), now),
        Err(Refusal::BadIndex)
    );
    // A snapshot without a party: no switch pick.
    publish(
        &mut channel,
        br#"{"battle":{"player":[]}}"#,
        2,
        in_menu(1, "command", 2),
        now,
    )
    .unwrap();
    let token = channel.token();
    assert_eq!(
        channel.submit(&pick(Kind::Switch, 0, token, "command", 2), now),
        Err(Refusal::BadIndex)
    );
    // An action carries no count: it is answered.
    channel
        .submit(&pick(Kind::Action, 0, token, "command", 2), now)
        .expect("no count needed");
}

#[test]
fn a_stale_snapshot_refuses_a_pick_but_a_fresh_one_does_not() {
    let then = Instant::now();
    let mut channel = Channel::new();
    publish(
        &mut channel,
        &standard_json(),
        1,
        in_menu(1, "command", 0),
        then,
    )
    .unwrap();
    let token = channel.token();
    channel
        .submit(
            &pick(Kind::Action, 0, token, "command", 0),
            then + SNAPSHOT_FRESH,
        )
        .expect("exactly fresh enough");
    let stale = then + SNAPSHOT_FRESH + Duration::from_millis(1);
    assert_eq!(
        channel.submit(&pick(Kind::Action, 0, token, "command", 0), stale),
        Err(Refusal::Stale)
    );
}

#[test]
fn a_new_run_forgets_the_snapshot_and_the_pick_but_not_the_sequence() {
    let now = Instant::now();
    let mut channel = Channel::new();
    publish(
        &mut channel,
        &standard_json(),
        1,
        in_menu(1, "command", 0),
        now,
    )
    .unwrap();
    let token = channel.token();
    channel
        .submit(&pick(Kind::Action, 0, token, "command", 0), now)
        .unwrap();
    channel.clear();
    assert!(channel.latest().is_none());
    assert_eq!(channel.take(2, in_menu(1, "command", 0)), None);
    assert_eq!(
        publish(&mut channel, b"{}", 0, in_menu(1, "command", 0), now),
        Ok(2),
        "the sequence keeps counting"
    );
}

/// The host reads a snapshot (its token), the game moves on and publishes again,
/// and the host's submit arrives: the old read is refused, the new one accepted.
/// The snapshot a read returns is the one whose token it names, so no read can
/// pair one snapshot's body with another's context.
#[test]
fn an_async_host_read_cannot_pick_for_a_menu_the_game_has_left() {
    let mut channel = Channel::new();
    let now = Instant::now();
    publish(
        &mut channel,
        &standard_json(),
        10,
        in_menu(1, "command", 0),
        now,
    )
    .unwrap();
    let read = channel.latest().unwrap().clone();
    assert_eq!(read.token, channel.token());

    // The game leaves the menu and enters the fight menu; the host has not read yet.
    observe(&mut channel, 11, between(1));
    publish(
        &mut channel,
        &standard_json(),
        12,
        in_menu(2, "fight", 0),
        now,
    )
    .unwrap();
    assert_eq!(
        channel.submit(&pick(Kind::Action, 0, read.token, "command", 0), now),
        Err(Refusal::IncarnationChanged),
        "the read's token is the command menu's"
    );
    let fresh = channel.latest().unwrap().clone();
    assert_eq!(
        fresh.observation.menu.as_deref(),
        Some("fight"),
        "the snapshot names its own menu"
    );
    channel
        .submit(&pick(Kind::Fight, 0, fresh.token, "fight", 0), now)
        .expect("the fight menu's own read");
}

/// The game moved on after the snapshot was published, but has not published yet:
/// the host's read still names the old token, which the game no longer observes.
#[test]
fn a_read_between_two_publishes_is_refused_once_the_game_observed_the_change() {
    let mut channel = Channel::new();
    let now = Instant::now();
    publish(
        &mut channel,
        &standard_json(),
        10,
        in_menu(1, "command", 0),
        now,
    )
    .unwrap();
    let read_token = channel.token();
    observe(&mut channel, 11, in_menu(2, "command", 2));
    assert_eq!(
        channel.submit(&pick(Kind::Action, 0, read_token, "command", 0), now),
        Err(Refusal::IncarnationChanged)
    );
}

#[test]
fn a_menu_without_its_entry_counter_is_no_menu() {
    let mut channel = Channel::new();
    let now = Instant::now();
    let bare = Observation {
        battle_id: Some(1),
        menu_id: None,
        menu: Some("command".to_string()),
        battler: Some(0),
    };
    publish(&mut channel, &standard_json(), 1, bare.clone(), now).unwrap();
    let token = channel.token();
    assert_eq!(
        channel.submit(&pick(Kind::Action, 0, token, "command", 0), now),
        Err(Refusal::MenuChanged),
        "observed as no menu: it cannot be told from a re-entry"
    );
    assert_eq!(channel.latest().unwrap().observation.menu, None);
}

#[test]
fn the_token_only_moves_on_a_change_and_never_goes_back() {
    let mut channel = Channel::new();
    let now = Instant::now();
    assert_eq!(channel.token(), 0);
    publish(
        &mut channel,
        &standard_json(),
        1,
        in_menu(1, "command", 0),
        now,
    )
    .unwrap();
    let one = channel.token();
    assert_eq!(one, 1);
    for frame in 2..20 {
        channel.take(frame, in_menu(1, "command", 0));
    }
    assert_eq!(channel.token(), one, "a steady menu keeps its token");
    observe(&mut channel, 20, between(1));
    observe(&mut channel, 21, between(1));
    assert_eq!(channel.token(), one + 1, "between menus is one incarnation");
    observe(&mut channel, 22, in_menu(1, "command", 0));
    assert!(channel.token() > one + 1);
}

#[test]
fn a_pick_for_another_battle_is_dropped_not_kept() {
    let mut channel = Channel::new();
    let now = Instant::now();
    publish(
        &mut channel,
        &standard_json(),
        10,
        in_menu(1, "fight", 0),
        now,
    )
    .unwrap();
    let token = channel.token();
    channel
        .submit(&pick(Kind::Fight, 0, token, "fight", 0), now)
        .unwrap();
    assert_eq!(
        channel.take(
            11,
            Observation {
                battle_id: Some(2),
                menu_id: Some(1),
                menu: Some("fight".into()),
                battler: Some(0)
            }
        ),
        None
    );
    assert_eq!(
        channel.take(12, in_menu(1, "fight", 0)),
        None,
        "nothing waits for the same battle later"
    );
}

#[test]
fn a_request_is_taken_and_answered_through_the_channel() {
    let now = Instant::now();
    let mut channel = Channel::new();
    assert_eq!(
        channel.request(request::SAVE, 0, now),
        Err(RequestRefusal::NoGame),
        "the preload took none yet"
    );
    assert_eq!(channel.take_request(now), None, "nothing queued to take");
    let id = channel.request(request::SAVE, 0, now).expect("queued");
    assert_eq!(
        channel.request(request::SAVE, 0, now),
        Err(RequestRefusal::Busy)
    );
    assert_eq!(channel.request_result(id, now), Status::Pending);
    let taken = channel.take_request(now).expect("the game takes it");
    assert_eq!((taken.id, taken.request, taken.arg), (id, request::SAVE, 0));
    assert_eq!(
        channel.request_result(id, now),
        Status::Pending,
        "taken is not answered"
    );
    assert!(!channel.answer_request(id + 1, request::OK, now));
    assert!(channel.answer_request(id, request::OK, now));
    assert_eq!(
        channel.request_result(id, now),
        Status::Answered(request::OK)
    );
}

#[test]
fn any_code_in_range_crosses_the_channel_with_its_argument() {
    let now = Instant::now();
    let mut channel = Channel::new();
    channel.take_request(now);
    // The well-known codes and a host's own one: the core carries each with its
    // argument and leaves the meaning to the host's preload.
    for (code, arg) in [
        (request::SAVE, 0),
        (request::FLY, 12),
        (request::WILD, 1),
        (request::MAX, 0),
        (777, -3),
    ] {
        let id = channel.request(code, arg, now).expect("queued");
        let taken = channel.take_request(now).expect("the game takes it");
        assert_eq!((taken.id, taken.request, taken.arg), (id, code, arg));
        assert!(channel.answer_request(id, request::OK, now));
        assert_eq!(
            channel.request_result(id, now),
            Status::Answered(request::OK)
        );
    }
    // 0 and above the maximum are outside the protocol.
    for outside in [0, request::MAX + 1, u32::MAX] {
        assert_eq!(
            channel.request(outside, 0, now),
            Err(RequestRefusal::Unknown),
            "code {outside} is outside 1..=MAX"
        );
    }
}

#[test]
fn a_new_run_forgets_a_request_and_its_id_is_never_reused() {
    let now = Instant::now();
    let mut channel = Channel::new();
    channel.take_request(now);
    let first = channel.request(request::SAVE, 0, now).expect("queued");
    channel.clear();
    assert_eq!(
        channel.request_result(first, now),
        Status::Unknown,
        "the last run's request is gone"
    );
    assert_eq!(channel.take_request(now), None);
    let second = channel.request(request::SAVE, 0, now).expect("queued");
    assert!(second > first);
}

#[test]
fn a_request_the_game_does_not_take_expires_on_the_core_clock() {
    let start = Instant::now();
    let mut channel = Channel::new();
    channel.take_request(start);
    let id = channel.request(request::SAVE, 0, start).expect("queued");
    let late = start + request::REQUEST_TTL;
    assert_eq!(
        channel.request_result(id, late),
        Status::Answered(request::EXPIRED)
    );
    assert_eq!(channel.take_request(late), None, "too late to take");
    assert_eq!(
        channel.request(request::SAVE, 0, late),
        Ok(id + 1),
        "expiry frees the queue"
    );
}
