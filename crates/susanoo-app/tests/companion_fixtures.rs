//! The snapshots the PokeDaisy preload emits on each supported engine variant
//! (`tests/companion/pokedaisy/fixtures/*.json`, produced by `variants.rb` with the
//! game's objects stubbed), fed to the channel exactly as the Ruby glue would: the
//! fight menu's battler, moves and party must be what the channel checks picks
//! against, and a pick must be accepted in its own incarnation only.

use std::path::PathBuf;
use std::time::Instant;

use serde_json::Value;
use susanoo::companion::channel::{Action, Channel, Kind, Observation, Pick, Refusal};

fn fixtures() -> Vec<(String, Value)> {
    let dir =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/companion/pokedaisy/fixtures");
    let mut found: Vec<(String, Value)> = std::fs::read_dir(&dir)
        .unwrap_or_else(|error| panic!("{}: {error}", dir.display()))
        .map(|entry| entry.expect("a directory entry").path())
        .filter(|path| path.extension().is_some_and(|e| e == "json"))
        .map(|path| {
            let text = std::fs::read_to_string(&path).expect("a fixture");
            let value: Value = serde_json::from_str(&text).expect("a fixture is JSON");
            (path.display().to_string(), value)
        })
        .collect();
    found.sort_by(|a, b| a.0.cmp(&b.0));
    found
}

#[test]
fn every_variant_fight_snapshot_is_checked_against_its_own_battler_and_menu() {
    let fixtures = fixtures();
    let variants: Vec<&str> = fixtures
        .iter()
        .map(|(_, v)| v["variant"].as_str().expect("a variant"))
        .collect();
    assert_eq!(
        variants,
        ["classic", "generic", "reborn"],
        "one fixture per supported variant"
    );

    for (path, fixture) in &fixtures {
        let publish = &fixture["publish"];
        let json = publish["json"]
            .as_str()
            .expect("the snapshot JSON")
            .as_bytes();
        let battle_id = publish["battle_id"].as_i64().expect("battle_id");
        let menu = publish["menu"].as_str().expect("menu").to_string();
        let battler = publish["menu_battler"].as_i64().expect("menu_battler");
        let menu_id = publish["menu_id"].as_u64().expect("menu_id");
        let frame = publish["frame"].as_u64().expect("frame");
        let observation = Observation {
            battle_id: Some(battle_id),
            menu_id: Some(menu_id),
            menu: Some(menu.clone()),
            battler: Some(battler),
        };

        // The preload's own JSON agrees with the typed context it sent.
        let parsed: Value = serde_json::from_slice(json).expect("JSON");
        let battle = &parsed["battle"];
        assert_eq!(
            battle["menu"].as_str(),
            Some(menu.as_str()),
            "{path}: the battle field's menu"
        );
        assert_eq!(
            battle["menuBattler"].as_i64(),
            Some(battler),
            "{path}: the battle field's battler"
        );

        let mut channel = Channel::new();
        let now = Instant::now();
        channel
            .publish(1, json, frame, observation.clone(), now)
            .unwrap_or_else(|refusal| {
                panic!("{path}: the preload's snapshot is refused: {refusal:?}")
            });
        let token = channel.token();
        assert_eq!(
            channel.latest().expect("published").observation,
            observation,
            "{path}: the context kept"
        );

        let expect = &fixture["expect"];
        let moves = expect["moves"].as_i64().expect("moves") as i32;
        let party = expect["party"].as_u64().expect("party") as usize;
        assert_eq!(
            parsed["party"].as_array().map(Vec::len),
            Some(party),
            "{path}: the party the snapshot lists"
        );

        let pick = |index: i32, token: u64| Pick {
            action: Action {
                kind: Kind::Fight,
                index,
            },
            token,
            battle_id,
            battler: Some(battler),
            menu: menu.clone(),
        };
        channel
            .submit(&pick(moves - 1, token), now)
            .unwrap_or_else(|refusal| panic!("{path}: the last move is refused: {refusal:?}"));
        assert_eq!(
            channel.submit(&pick(moves, token), now),
            Err(Refusal::BadIndex),
            "{path}: one past the active battler's moves"
        );
        assert_eq!(
            channel.submit(&pick(0, token.wrapping_sub(1)), now),
            Err(Refusal::IncarnationChanged),
            "{path}: a token from another incarnation"
        );
        // The game takes it once, in its own menu, with its own battler.
        let taken = channel.take(frame, observation);
        assert_eq!(
            taken,
            Some(Action {
                kind: Kind::Fight,
                index: moves - 1
            }),
            "{path}: taken in its menu"
        );
    }
}
