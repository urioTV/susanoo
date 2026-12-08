//! Susanoo's quick save, in a real VM: the game serves a capture and a restore
//! from its own frame boundary (`Graphics.update`), and a save → change → load
//! round trip brings the game's globals back.
//!
//! One VM per process, so this file holds one test. The game is a stand-in for
//! the stock RGSS one: a `Scene_Map`, the `$game_*` objects and the Essentials
//! globals, all plain Ruby objects, and a `Graphics.update` that counts frames.
//! Everything the Rust side does is what the libretro core does:
//! `quicksave::capture`/`restore` on the frontend's thread, while the game's
//! thread runs `Graphics.update`.

use std::time::{Duration, Instant};

use magnus::{RString, Ruby};
use susanoo::quicksave::{self, Failure, NO_STATE, NOT_SAFE, RESTORE_FAILED};
use susanoo_ruby::vm::{Options, Vm};

/// The game: the objects a stock RGSS game has on the field, plus one Essentials
/// global, a global that cannot be marshalled and a frame counter.
const GAME: &str = r#"
module Graphics
  def self.update
    $frames = ($frames || 0) + 1
  end
end

class Scene_Map
  def initialize
    $scene_instances = ($scene_instances || 0) + 1
  end
end

class Scene_Battle
  def initialize
  end
end

class Game_Map
  attr_accessor :map_id
  def initialize
    @map_id = 5
    @events = {}
  end
  def interpreter
    nil
  end
end

class Game_Player
  attr_accessor :x, :y
  def initialize
    @x = 3
    @y = 4
  end
end

class Game_Party
  attr_accessor :gold
  def initialize
    @gold = 100
  end
end

class Game_System
  attr_accessor :timer
  def initialize
    @timer = 0
  end
end

class Game_Temp
  attr_accessor :in_battle, :battle_calling, :menu_calling, :in_menu,
                :message_window_showing, :transition_processing, :player_transferring
end

$frames = 0
$scene = Scene_Map.new
$game_map = Game_Map.new
$game_player = Game_Player.new
$game_party = Game_Party.new
$game_system = Game_System.new
$game_temp = Game_Temp.new
$game_switches = [false, true]
$game_variables = [0, 42]
$PokemonBag = { "Potion" => 2 }
# Not part of a game's state, and not marshallable: the capture leaves it out.
$game_cache = proc { :nothing }
"#;

fn eval<T: magnus::TryConvert>(ruby: &Ruby, code: &str) -> T {
    ruby.eval::<T>(code)
        .unwrap_or_else(|error| panic!("{code}: {error}"))
}

fn run(ruby: &Ruby, code: &str) {
    ruby.eval::<magnus::Value>(code)
        .unwrap_or_else(|error| panic!("{code}: {error}"));
}

fn eval_bytes(ruby: &Ruby, code: &str) -> Vec<u8> {
    let text: RString = eval(ruby, code);
    // SAFETY: the string is the VM's and nothing runs Ruby before the copy.
    unsafe { text.as_slice() }.to_vec()
}

/// Runs the game's frames until `waiter` is answered. The game's own hook serves
/// the request from `Graphics.update`, as it does in a game.
fn frames_until<T>(ruby: &Ruby, waiter: std::thread::ScopedJoinHandle<'_, T>) -> T {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !waiter.is_finished() {
        assert!(
            Instant::now() < deadline,
            "the game did not serve the request"
        );
        let _: magnus::Value = ruby.eval("Graphics.update").expect("a frame");
    }
    waiter.join().expect("the game's thread")
}

/// Asks for a capture on another thread while this one runs the game's frames,
/// as the core and the game do.
fn capture_with(ruby: &Ruby) -> Result<quicksave::Captured, Failure> {
    std::thread::scope(|scope| {
        let waiter = scope.spawn(|| quicksave::capture(Duration::from_secs(5)));
        frames_until(ruby, waiter)
    })
}

fn restore_with(ruby: &Ruby, payload: &[u8]) -> Result<(), Failure> {
    std::thread::scope(|scope| {
        let waiter = scope.spawn(|| quicksave::restore(payload, Duration::from_secs(5)));
        frames_until(ruby, waiter)
    })
}

#[test]
fn a_save_change_and_load_round_trip_restores_the_games_state() {
    quicksave::enable();
    let vm = Vm::start(&Options::default()).expect("the VM starts");
    let ruby = vm.ruby();
    ruby.eval::<magnus::Value>(GAME).expect("the fixture game");
    quicksave::install(ruby).expect("the quick save installs");

    // 1. A capture, served at the game's frame boundary.
    let captured = capture_with(ruby).expect("a capture on the field");
    assert!(
        captured.payload.starts_with(&[0x04, 0x08]),
        "one Marshal payload"
    );
    assert_eq!(
        captured.skipped,
        vec!["$game_cache".to_string()],
        "the Proc global is left out and reported"
    );
    let scene_before: i64 = eval(ruby, "$scene.object_id");
    assert!(
        eval::<i64>(ruby, "$frames") >= 1,
        "the game's own frame ran"
    );

    // 2. The game moves on: different objects, different values.
    run(
        ruby,
        r#"
        $game_party.gold = 7
        $game_player.x = 99
        $game_variables[1] = 1
        $PokemonBag = { "Potion" => 0 }
        $scene = Scene_Map.new
        "#,
    );
    assert_eq!(eval::<i64>(ruby, "$game_party.gold"), 7);

    // 3. A restore puts the saved objects back, at the same frame boundary.
    restore_with(ruby, &captured.payload).expect("a restore on the field");
    assert_eq!(eval::<i64>(ruby, "$game_party.gold"), 100, "the party");
    assert_eq!(eval::<i64>(ruby, "$game_player.x"), 3, "the player");
    assert_eq!(eval::<i64>(ruby, "$game_variables[1]"), 42, "the variables");
    assert_eq!(
        eval::<i64>(ruby, "$PokemonBag['Potion']"),
        2,
        "the Essentials bag"
    );
    assert_eq!(eval::<i64>(ruby, "$game_map.map_id"), 5, "the map");
    assert_eq!(
        eval::<String>(ruby, "$scene.class.name"),
        "Scene_Map",
        "the scene is rebuilt"
    );
    assert_ne!(
        eval::<i64>(ruby, "$scene.object_id"),
        scene_before,
        "a new scene, not the old one's state"
    );
    assert_eq!(
        eval::<String>(ruby, "$game_cache.class.name"),
        "Proc",
        "a global left out of the state is not touched"
    );

    // 4. Not on the field: a battle, a message, a transition or an event. Each
    // refusal is the game's, with its code, and nothing is taken.
    run(ruby, "$scene = Scene_Battle.new");
    let refused = capture_with(ruby).expect_err("a battle refuses a capture");
    assert_eq!(
        (refused.code, refused.message.as_str()),
        (NOT_SAFE, "not on the field")
    );
    run(
        ruby,
        "$scene = Scene_Map.new; $game_temp.message_window_showing = true",
    );
    assert_eq!(capture_with(ruby).expect_err("a message").code, NOT_SAFE);
    run(
        ruby,
        "$game_temp.message_window_showing = false; $game_temp.transition_processing = true",
    );
    assert_eq!(capture_with(ruby).expect_err("a transition").code, NOT_SAFE);
    run(ruby, "$game_temp.transition_processing = false");

    // 5. A game without the state a save needs is refused, not saved empty.
    run(ruby, "$game_party = nil");
    assert_eq!(capture_with(ruby).expect_err("no party").code, NO_STATE);
    run(ruby, "$game_party = Game_Party.new");

    // 6. A state of another payload version, or with no globals, is refused
    // before anything is assigned.
    let bad_version = eval_bytes(ruby, "Marshal.dump({ 'version' => 99, 'globals' => {} })");
    assert_eq!(
        restore_with(ruby, &bad_version)
            .expect_err("another version")
            .code,
        RESTORE_FAILED
    );
    let no_globals = eval_bytes(ruby, "Marshal.dump({ 'version' => 1 })");
    assert_eq!(
        restore_with(ruby, &no_globals)
            .expect_err("no globals")
            .code,
        RESTORE_FAILED
    );
    assert_eq!(
        eval::<i64>(ruby, "$game_party.gold"),
        100,
        "nothing changed"
    );

    // 7. A game's own policy: what is safe and how the scene comes back.
    run(
        ruby,
        r#"
        module SusanooQuickSaveGame
          module_function
          def field_free?
            false
          end
        end
        "#,
    );
    assert_eq!(
        capture_with(ruby).expect_err("the game's own policy").code,
        NOT_SAFE
    );
    run(ruby, "Object.send(:remove_const, :SusanooQuickSaveGame)");

    // The stock path again, after the game's policy is gone.
    restore_with(ruby, &captured.payload).expect("the stock path restores");
    assert_eq!(eval::<i64>(ruby, "$game_party.gold"), 100);
}
