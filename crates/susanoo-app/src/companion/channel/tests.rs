use std::time::{Duration, Instant};

use super::*;

/// A snapshot in the shape PokeDaisy's preload publishes (only the parts the
/// channel reads, plus a battler's moves): a battle in the fight menu for the
/// battler at index 2, with two battlers and a party of three.
fn battle_json(menu: &str, moves: usize) -> Vec<u8> {
    let moves: Vec<String> = (0..moves)
        .map(|i| format!("{{\"name\":\"M{i}\"}}"))
        .collect();
    format!(
        "{{\"v\":9,\"frame\":900,\"party\":[{{}},{{}},{{}}],\"battle\":{{\"menu\":\"{menu}\",\"menuBattler\":2,\"player\":[{{\"index\":0,\"moves\":[]}},{{\"index\":2,\"moves\":[{}]}}],\"foes\":[]}}}}",
        moves.join(",")
    )
    .into_bytes()
}

fn publish(
    channel: &mut Channel,
    json: &[u8],
    frame: u64,
    battle: Option<i64>,
    menu: Option<&str>,
    now: Instant,
) -> Result<u64, Refusal> {
    channel.publish(
        i64::from(PROTOCOL),
        json,
        frame,
        battle,
        menu.map(str::to_string),
        now,
    )
}

fn action(kind: Kind, index: i32) -> Action {
    Action { kind, index }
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
fn a_snapshot_is_kept_as_published_and_numbered() {
    let mut channel = Channel::new();
    let now = Instant::now();
    assert!(channel.latest().is_none());
    let json = br#"{"v":9,"frame":5}"#;
    assert_eq!(publish(&mut channel, json, 5, None, None, now), Ok(1));
    let snapshot = channel.latest().expect("the snapshot");
    assert_eq!(snapshot.json, json);
    assert_eq!((snapshot.seq, snapshot.frame), (1, 5));
    assert!(channel.newer_than(0).is_some());
    assert!(channel.newer_than(1).is_none(), "the reader has seen it");
    assert_eq!(publish(&mut channel, json, 6, None, None, now), Ok(2));
    assert!(channel.newer_than(1).is_some());
}

#[test]
fn a_snapshot_is_refused_on_another_protocol_empty_too_big_or_not_an_object() {
    let mut channel = Channel::new();
    let now = Instant::now();
    assert_eq!(
        channel.publish(2, b"{}", 0, None, None, now),
        Err(Refusal::Protocol)
    );
    assert_eq!(
        channel.publish(0, b"{}", 0, None, None, now),
        Err(Refusal::Protocol)
    );
    assert_eq!(
        publish(&mut channel, b"", 0, None, None, now),
        Err(Refusal::Empty)
    );
    assert_eq!(
        publish(&mut channel, b"[1,2]", 0, None, None, now),
        Err(Refusal::NotAnObject)
    );
    assert_eq!(
        publish(&mut channel, b"\"text\"", 0, None, None, now),
        Err(Refusal::NotAnObject)
    );
    assert_eq!(
        publish(&mut channel, b"{\"broken\":", 0, None, None, now),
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
        publish(&mut channel, &big, 0, None, None, now).is_ok(),
        "exactly the bound is kept"
    );
    big.push(b' ');
    assert_eq!(
        publish(&mut channel, &big, 0, None, None, now),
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
        &battle_json("command", 4),
        100,
        Some(7),
        Some("command"),
        now,
    )
    .unwrap();
    channel
        .submit(action(Kind::Action, 0), 7, Some("command"), now)
        .unwrap();
    // Not yet: the game is between menus.
    assert_eq!(channel.take(101, Some(7), None), None);
    assert_eq!(
        channel.take(102, Some(7), Some("command")),
        Some(action(Kind::Action, 0))
    );
    assert_eq!(
        channel.take(103, Some(7), Some("command")),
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
        publish(
            &mut channel,
            &battle_json(menu, 4),
            10,
            Some(1),
            Some(menu),
            now,
        )
        .unwrap();
        channel
            .submit(action(kind, index), 1, Some(menu), now)
            .unwrap();
        assert_eq!(
            channel.take(11, Some(1), Some(menu)),
            Some(action(kind, index)),
            "{kind:?} in {menu}"
        );
    }
}

#[test]
fn a_pick_for_a_menu_the_game_is_not_in_is_dropped() {
    let now = Instant::now();
    let mut channel = Channel::new();
    publish(
        &mut channel,
        &battle_json("fight", 4),
        10,
        Some(1),
        Some("fight"),
        now,
    )
    .unwrap();
    channel
        .submit(action(Kind::Fight, 1), 1, Some("fight"), now)
        .unwrap();
    assert_eq!(
        channel.take(11, Some(1), Some("bag")),
        None,
        "the bag is open"
    );
    assert_eq!(
        channel.take(12, Some(1), Some("fight")),
        None,
        "and it is gone for good"
    );
}

#[test]
fn a_pick_for_another_battle_is_dropped_not_kept() {
    let now = Instant::now();
    let mut channel = Channel::new();
    publish(
        &mut channel,
        &battle_json("fight", 4),
        10,
        Some(1),
        Some("fight"),
        now,
    )
    .unwrap();
    channel
        .submit(action(Kind::Fight, 0), 1, Some("fight"), now)
        .unwrap();
    assert_eq!(channel.take(11, Some(2), Some("fight")), None);
    assert_eq!(
        channel.take(12, Some(1), Some("fight")),
        None,
        "a later battle with the same id gets nothing"
    );
    channel
        .submit(action(Kind::Fight, 0), 1, Some("fight"), now)
        .unwrap();
    assert_eq!(
        channel.take(13, None, Some("fight")),
        None,
        "the battle is over"
    );
}

#[test]
fn a_pick_expires_after_its_frames_not_its_seconds() {
    let now = Instant::now();
    let mut channel = Channel::new();
    publish(
        &mut channel,
        &battle_json("fight", 4),
        100,
        Some(1),
        Some("fight"),
        now,
    )
    .unwrap();
    channel
        .submit(action(Kind::Fight, 0), 1, Some("fight"), now)
        .unwrap();
    // Between menus it waits; the TTL counts game frames, not seconds.
    assert_eq!(
        channel.take(100 + ACTION_TTL_FRAMES, Some(1), None),
        None,
        "exactly on the TTL: still waiting"
    );
    assert_eq!(
        channel.take(100 + ACTION_TTL_FRAMES, Some(1), Some("fight")),
        Some(action(Kind::Fight, 0))
    );

    channel
        .submit(action(Kind::Fight, 0), 1, Some("fight"), now)
        .unwrap();
    assert_eq!(
        channel.take(280 + ACTION_TTL_FRAMES + 1, Some(1), None),
        None,
        "one frame too late: dropped"
    );
    assert_eq!(
        channel.take(280 + ACTION_TTL_FRAMES + 1, Some(1), Some("fight")),
        None,
        "and nothing is left"
    );
}

#[test]
fn a_later_pick_replaces_a_pending_one() {
    let now = Instant::now();
    let mut channel = Channel::new();
    publish(
        &mut channel,
        &battle_json("command", 4),
        1,
        Some(1),
        Some("command"),
        now,
    )
    .unwrap();
    channel
        .submit(action(Kind::Action, 0), 1, Some("command"), now)
        .unwrap();
    channel
        .submit(action(Kind::Action, 3), 1, Some("command"), now)
        .unwrap();
    assert_eq!(
        channel.take(2, Some(1), Some("command")),
        Some(action(Kind::Action, 3))
    );
}

#[test]
fn a_pick_needs_a_snapshot_a_battle_and_the_menu_the_panel_saw() {
    let now = Instant::now();
    let mut channel = Channel::new();
    assert_eq!(
        channel.submit(action(Kind::Action, 0), 1, Some("command"), now),
        Err(Refusal::NoSnapshot)
    );

    publish(&mut channel, b"{\"party\":[]}", 1, None, None, now).unwrap();
    assert_eq!(
        channel.submit(action(Kind::Action, 0), 1, None, now),
        Err(Refusal::NoBattle)
    );

    publish(
        &mut channel,
        &battle_json("command", 4),
        2,
        Some(1),
        Some("command"),
        now,
    )
    .unwrap();
    assert_eq!(
        channel.submit(action(Kind::Action, 0), 9, Some("command"), now),
        Err(Refusal::BattleChanged)
    );
    assert_eq!(
        channel.submit(action(Kind::Action, 0), 1, Some("fight"), now),
        Err(Refusal::MenuChanged)
    );
    assert_eq!(
        channel.submit(action(Kind::Action, 0), 1, None, now),
        Err(Refusal::MenuChanged)
    );
    channel
        .submit(action(Kind::Action, 0), 1, Some("command"), now)
        .expect("the panel saw what the game shows");
}

#[test]
fn a_pick_is_refused_in_a_menu_that_does_not_take_it_or_out_of_range() {
    let now = Instant::now();
    let mut channel = Channel::new();
    publish(
        &mut channel,
        &battle_json("command", 2),
        1,
        Some(1),
        Some("command"),
        now,
    )
    .unwrap();
    assert_eq!(
        channel.submit(action(Kind::Fight, 0), 1, Some("command"), now),
        Err(Refusal::WrongMenu)
    );
    assert_eq!(
        channel.submit(action(Kind::Back, 0), 1, Some("command"), now),
        Err(Refusal::WrongMenu)
    );
    assert_eq!(
        channel.submit(action(Kind::Action, 4), 1, Some("command"), now),
        Err(Refusal::BadIndex)
    );
    assert_eq!(
        channel.submit(action(Kind::Action, -1), 1, Some("command"), now),
        Err(Refusal::BadIndex)
    );
    assert_eq!(
        channel.submit(action(Kind::Switch, 3), 1, Some("command"), now),
        Err(Refusal::BadIndex),
        "party has three"
    );
    channel
        .submit(action(Kind::Switch, 2), 1, Some("command"), now)
        .expect("the last party slot");

    publish(
        &mut channel,
        &battle_json("fight", 2),
        2,
        Some(1),
        Some("fight"),
        now,
    )
    .unwrap();
    assert_eq!(
        channel.submit(action(Kind::Fight, 2), 1, Some("fight"), now),
        Err(Refusal::BadIndex),
        "two moves"
    );
    channel
        .submit(action(Kind::Fight, 1), 1, Some("fight"), now)
        .expect("the second move");
}

#[test]
fn the_moves_checked_are_those_of_the_battler_the_menu_is_for() {
    let now = Instant::now();
    let mut channel = Channel::new();
    // battler 0 has no moves; the fight menu is for battler 2, which has one.
    publish(
        &mut channel,
        &battle_json("fight", 1),
        1,
        Some(1),
        Some("fight"),
        now,
    )
    .unwrap();
    assert_eq!(
        channel.submit(action(Kind::Fight, 1), 1, Some("fight"), now),
        Err(Refusal::BadIndex)
    );
    channel
        .submit(action(Kind::Fight, 0), 1, Some("fight"), now)
        .expect("its one move");
}

#[test]
fn a_stale_snapshot_refuses_a_pick() {
    let then = Instant::now();
    let mut channel = Channel::new();
    publish(
        &mut channel,
        &battle_json("command", 4),
        1,
        Some(1),
        Some("command"),
        then,
    )
    .unwrap();
    let fresh = then + SNAPSHOT_FRESH;
    channel
        .submit(action(Kind::Action, 0), 1, Some("command"), fresh)
        .expect("exactly fresh enough");
    let stale = then + SNAPSHOT_FRESH + Duration::from_millis(1);
    assert_eq!(
        channel.submit(action(Kind::Action, 0), 1, Some("command"), stale),
        Err(Refusal::Stale)
    );
}

#[test]
fn a_new_run_forgets_the_snapshot_and_the_pick_but_not_the_sequence() {
    let now = Instant::now();
    let mut channel = Channel::new();
    publish(
        &mut channel,
        &battle_json("command", 4),
        1,
        Some(1),
        Some("command"),
        now,
    )
    .unwrap();
    channel
        .submit(action(Kind::Action, 0), 1, Some("command"), now)
        .unwrap();
    channel.clear();
    assert!(channel.latest().is_none());
    assert_eq!(channel.take(2, Some(1), Some("command")), None);
    assert_eq!(
        publish(&mut channel, b"{}", 0, None, None, now),
        Ok(2),
        "the sequence keeps counting"
    );
}

#[test]
fn the_counts_come_from_the_snapshot_and_nothing_else_is_trusted() {
    assert_eq!(
        parse_counts(b"{}"),
        Ok(Counts {
            party: None,
            moves: None
        })
    );
    assert_eq!(
        parse_counts(&battle_json("command", 3)),
        Ok(Counts {
            party: Some(3),
            moves: Some(3)
        })
    );
    // No battle: no moves; a battler list without the named index: no moves.
    let no_match =
        br#"{"party":[{}],"battle":{"menuBattler":5,"player":[{"index":0,"moves":[{}]}]}}"#;
    assert_eq!(
        parse_counts(no_match),
        Ok(Counts {
            party: Some(1),
            moves: None
        })
    );
}

#[test]
fn the_game_frame_only_moves_forward() {
    let now = Instant::now();
    let mut channel = Channel::new();
    publish(
        &mut channel,
        &battle_json("fight", 4),
        500,
        Some(1),
        Some("fight"),
        now,
    )
    .unwrap();
    // An older frame reported later does not make the pick older than it was.
    channel.take(10, Some(1), None);
    channel
        .submit(action(Kind::Fight, 0), 1, Some("fight"), now)
        .unwrap();
    assert_eq!(
        channel.take(500 + ACTION_TTL_FRAMES, Some(1), Some("fight")),
        Some(action(Kind::Fight, 0))
    );
}
