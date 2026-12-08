//! Save states end to end: a real game, `retro_serialize`, the game moving on,
//! `retro_unserialize`, and the game back where it was.
//!
//! This builds a tiny RGSS1 game (a `Game.ini`, a `Data/Scripts.rxdata` made
//! here) whose script keeps a map scene, the `$game_*` objects and a status file
//! in the frontend's save directory, loads it through the same exported entry
//! points a frontend calls, and checks:
//!
//! - `retro_serialize_size` is one positive size while a game runs;
//! - a state is taken (the container's magic included) and restores the game's
//!   own globals: the player's tile comes back, the frames do not;
//! - a state of another game (a flipped fingerprint), a state of another format
//!   and a truncated state are refused, and nothing is applied;
//! - a capture off the field (a message window up) is refused, not taken;
//! - nothing is written into the game's folder.
//!
//! The engine draws with wgpu, so the test needs an offscreen GPU adapter (the
//! same rule as `lifecycle.rs`): it is `#[ignore]`d and run by hand with the
//! host's Vulkan/GL loader:
//!
//! ```text
//! LD_LIBRARY_PATH=/run/opengl-driver/lib cargo nextest run -p susanoo-libretro \
//!   --run-ignored all
//! ```

use std::ffi::{CString, c_char, c_void};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, OnceLock};

mod fixture;

use fixture::Game;

use susanoo_libretro::abi::{
    AudioSample, AudioSampleBatch, GameGeometry, GameInfo, InputPoll, InputState, SystemInfo,
    VideoRefresh, environment, pixel_format,
};
use susanoo_libretro::{
    retro_get_system_info, retro_init, retro_load_game, retro_run, retro_serialize,
    retro_serialize_size, retro_set_audio_sample, retro_set_audio_sample_batch,
    retro_set_environment, retro_set_input_poll, retro_set_input_state, retro_set_video_refresh,
    retro_unload_game, retro_unserialize, susanoo_libretro_set_data_dir,
};

/// The container the core writes (`crates/susanoo-libretro/src/state.rs`).
const MAGIC: &[u8; 8] = b"SUSQSTAT";
/// The header's size, and the fingerprint's offset and length.
const HEADER: usize = 64;
const FINGERPRINT: std::ops::Range<usize> = 16..48;

/// The game: the state a stock RPG Maker XP game keeps on the field, a frame
/// counter that is *not* `$game_*` (so a state must not restore it), and a
/// control file that puts a message window up (a state may not be taken then).
const STATE_SCRIPT: &str = r##"
class Scene_Map
  def initialize
  end
end

class Game_Map
  def initialize
    @map_id = 7
    @events = {}
  end
  def map_id
    @map_id
  end
  def interpreter
    nil
  end
end

class Game_Player
  attr_accessor :x, :y
  def initialize
    @x = 0
    @y = 0
  end
end

class Game_Party
  attr_accessor :gold
  def initialize
    @gold = 10
  end
end

class Game_System
  def initialize
    @timer = 0
  end
end

class Game_Temp
  attr_accessor :message_window_showing
end

$scene = Scene_Map.new
$game_map = Game_Map.new
$game_player = Game_Player.new
$game_party = Game_Party.new
$game_system = Game_System.new
$game_temp = Game_Temp.new
$game_switches = []
$game_variables = []

dir = System.data_directory
status = File.join(dir, "state-status.txt")
control = File.join(dir, "state-message")
bump = File.join(dir, "state-bump")
seen = File.join(dir, "state-seen.txt")

bitmap = Bitmap.new(640, 480)
bitmap.fill_rect(0, 0, 640, 480, Color.new(0, 0, 0))
sprite = Sprite.new
sprite.bitmap = bitmap

frames = 0
loop do
  # The game's own state, moved on by the test through a file: while it is
  # there every frame sets a different gold, so only a restored state can bring
  # the saved 10 back.
  $game_party.gold = File.exist?(bump) ? 999 : 10
  $game_temp.message_window_showing = File.exist?(control)
  Graphics.update
  # What the frame boundary saw, after a restore would have applied.
  File.open(seen, "ab") { |f| f.write("#{$game_party.gold}\n") }
  frames += 1
  $game_player.x += 1
  File.open(status, "wb") { |f| f.write("#{frames} #{$game_player.x}") }
end
"##;
/* ---- what the frontend sees --------------------------------------------- */

static SYSTEM_DIR: OnceLock<CString> = OnceLock::new();
static SAVE_DIR: OnceLock<CString> = OnceLock::new();
static PIXEL_FORMAT: AtomicU32 = AtomicU32::new(u32::MAX);
static FRAMES: Mutex<u64> = Mutex::new(0);

unsafe extern "C" fn env(cmd: u32, data: *mut c_void) -> bool {
    match cmd {
        environment::GET_SYSTEM_DIRECTORY => {
            // SAFETY: the command's contract is `const char **`.
            unsafe { *(data as *mut *const c_char) = SYSTEM_DIR.get().unwrap().as_ptr() };
            true
        }
        environment::GET_SAVE_DIRECTORY => {
            // SAFETY: as above.
            unsafe { *(data as *mut *const c_char) = SAVE_DIR.get().unwrap().as_ptr() };
            true
        }
        environment::SET_PIXEL_FORMAT => {
            // SAFETY: the command's contract is `enum retro_pixel_format *`.
            let format = unsafe { *(data as *const u32) };
            PIXEL_FORMAT.store(format, Ordering::SeqCst);
            format == pixel_format::XRGB8888
        }
        environment::SET_GEOMETRY => {
            // SAFETY: the command's contract is `struct retro_game_geometry *`.
            let _ = unsafe { *(data as *const GameGeometry) };
            true
        }
        environment::SHUTDOWN => true,
        // No log interface: `retro_log_printf_t` is a C variadic function, and
        // Rust cannot define one. The core falls back to stderr.
        _ => false,
    }
}

unsafe extern "C" fn video(data: *const c_void, _width: u32, _height: u32, _pitch: usize) {
    if !data.is_null() {
        *FRAMES.lock().unwrap() += 1;
    }
}

unsafe extern "C" fn audio(_left: i16, _right: i16) {}
unsafe extern "C" fn audio_batch(_samples: *const i16, frames: usize) -> usize {
    frames
}
unsafe extern "C" fn poll() {}
unsafe extern "C" fn input_state(_port: u32, _device: u32, _index: u32, _id: u32) -> i16 {
    0
}

/// One frame, and a beat: the game's status file is written after its frame.
fn run(frames: usize) {
    for _ in 0..frames {
        retro_run();
        // The engine's thread writes the game's status file after the frame it
        // published, which this call just took: give it that moment.
        std::thread::yield_now();
    }
}

/// The game's status file: its frame counter and the player's tile.
fn status(game: &Game) -> (u64, i64) {
    let text = std::fs::read_to_string(game.save.join("state-status.txt")).unwrap_or_default();
    let mut parts = text.split_whitespace();
    let read = |part: Option<&str>| part.and_then(|n| n.parse::<i64>().ok()).unwrap_or(-1);
    (read(parts.next()).max(0) as u64, read(parts.next()))
}

/// What the game's own frames saw at their boundary: the party's gold, one
/// line a frame, in order.
fn seen(game: &Game) -> Vec<i64> {
    std::fs::read_to_string(game.save.join("state-seen.txt"))
        .unwrap_or_default()
        .lines()
        .filter_map(|line| line.trim().parse::<i64>().ok())
        .collect()
}

#[test]
#[ignore = "requires an offscreen GPU adapter (run it as `rs-test-gpu`, see the module docs)"]
fn a_state_restores_the_games_own_globals_and_refuses_everything_else() {
    let game = Game::build("states", STATE_SCRIPT);
    SYSTEM_DIR
        .set(CString::new(game.system.to_string_lossy().as_ref()).unwrap())
        .ok();
    SAVE_DIR
        .set(CString::new(game.save.to_string_lossy().as_ref()).unwrap())
        .ok();
    let before = game.files();

    // The frontend's setup, in the order a frontend does it.
    unsafe { retro_set_environment(env) };
    unsafe { retro_set_video_refresh(video as VideoRefresh) };
    unsafe { retro_set_audio_sample(audio as AudioSample) };
    unsafe { retro_set_audio_sample_batch(audio_batch as AudioSampleBatch) };
    unsafe { retro_set_input_poll(poll as InputPoll) };
    unsafe { retro_set_input_state(input_state as InputState) };
    retro_init();
    assert_eq!(
        retro_serialize_size(),
        0,
        "no game, no state buffer to name"
    );

    let mut info = SystemInfo {
        library_name: std::ptr::null(),
        library_version: std::ptr::null(),
        valid_extensions: std::ptr::null(),
        need_fullpath: false,
        block_extract: true,
    };
    unsafe { retro_get_system_info(&mut info) };

    let engine_data = game.root.join("engine-data");
    let engine_data_path = CString::new(engine_data.to_string_lossy().as_ref()).unwrap();
    unsafe { susanoo_libretro_set_data_dir(engine_data_path.as_ptr()) };

    let game_info = GameInfo {
        path: game.ini.as_ptr(),
        data: std::ptr::null(),
        meta: std::ptr::null(),
        size: 0,
    };
    assert!(unsafe { retro_load_game(&game_info) }, "the game loads");
    assert_eq!(PIXEL_FORMAT.load(Ordering::SeqCst), pixel_format::XRGB8888);

    run(10);
    let (frames_at_save, x_at_save) = status(&game);
    assert!(frames_at_save > 0, "the game runs: {frames_at_save}");
    assert!(x_at_save > 0, "the player walks");
    assert_eq!(
        seen(&game).last().copied(),
        Some(10),
        "the party's gold is the fixture's 10"
    );

    // The size is the container's capacity, one number for the session.
    let size = retro_serialize_size();
    assert!(size > 0, "a running game has save states");
    let mut state = vec![0xAAu8; size];

    // A capture, on the frame the engine was waiting on.
    let taken = unsafe { retro_serialize(state.as_mut_ptr().cast(), state.len()) };
    assert!(taken, "a state is taken on the field");
    assert_eq!(&state[..8], &MAGIC[..], "the container's magic");
    let payload_len = u64::from_le_bytes(state[48..56].try_into().unwrap()) as usize;
    assert!(payload_len > 0, "a payload was written");
    assert_eq!(
        &state[HEADER..HEADER + 2],
        &[0x04, 0x08],
        "one Marshal hash"
    );
    assert!(
        state[HEADER + payload_len..].iter().all(|byte| *byte == 0),
        "the rest of the buffer is zeroed"
    );
    let fingerprint = state[FINGERPRINT].to_vec();
    assert_ne!(fingerprint, vec![0u8; 32], "the game's fingerprint");

    // The game moves on: the player's tile, the frames, and the party's gold
    // (a file tells it to).
    std::fs::write(game.save.join("state-bump"), b"1").unwrap();
    run(10);
    let (frames_after, x_after) = status(&game);
    assert!(frames_after > frames_at_save, "the game ran on");
    assert!(x_after > x_at_save, "the player moved on");
    assert_eq!(seen(&game).last().copied(), Some(999), "the game changed");

    // Off the field (a message window up) a state is refused, not taken.
    std::fs::write(game.save.join("state-message"), b"1").unwrap();
    run(3);
    assert!(
        !unsafe { retro_serialize(state.as_mut_ptr().cast(), state.len()) },
        "a message window refuses a capture"
    );
    std::fs::remove_file(game.save.join("state-message")).unwrap();
    run(3);

    // Back to the state: the party's gold is the saved 10 again (the running
    // game only ever writes 999 while the bump file is there), and the player
    // is back near the saved tile.
    let before_restore = seen(&game).len();
    assert!(
        unsafe { retro_unserialize(state.as_ptr().cast(), state.len()) },
        "the state loads"
    );
    run(6);
    let all_seen = seen(&game);
    let during_restore = &all_seen[before_restore.min(all_seen.len())..];
    assert!(
        during_restore.contains(&10),
        "the saved state is back: {during_restore:?}"
    );
    let (frames_restored, x_restored) = status(&game);
    assert!(
        frames_restored > frames_after,
        "the world moved on after the restore: {frames_restored} > {frames_after}"
    );
    assert!(
        x_restored < x_after && x_restored >= x_at_save,
        "the player's tile came back: {x_restored} after {x_after}, saved at {x_at_save}"
    );

    // A state of another game, of another format, or truncated: refused, and
    // the running game is untouched.
    let mut other_game = state.clone();
    other_game[FINGERPRINT.start] ^= 0xFF;
    assert!(
        !unsafe { retro_unserialize(other_game.as_ptr().cast(), other_game.len()) },
        "another game's state is refused"
    );
    let mut other_format = state.clone();
    other_format[8..12].copy_from_slice(&99u32.to_le_bytes());
    assert!(
        !unsafe { retro_unserialize(other_format.as_ptr().cast(), other_format.len()) },
        "another format is refused"
    );
    let mut magic = state.clone();
    magic[0] = b'X';
    assert!(
        !unsafe { retro_unserialize(magic.as_ptr().cast(), magic.len()) },
        "garbage is refused"
    );
    assert!(
        !unsafe { retro_unserialize(state.as_ptr().cast(), HEADER + payload_len - 1) },
        "a truncated state is refused"
    );
    assert!(
        !unsafe { retro_unserialize(std::ptr::null(), 0) },
        "no state is refused"
    );
    run(3);
    let (_, x_after_refusals) = status(&game);
    assert!(
        x_after_refusals > x_restored,
        "a refused state changed nothing"
    );

    // The game's folder is still the game's.
    assert_eq!(game.files(), before, "nothing written into the game folder");

    retro_unload_game();
}
