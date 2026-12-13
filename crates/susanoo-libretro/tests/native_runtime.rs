// The native runtime's own controls, and only a build that runs it: with both
// features on (`--all-features`) the core selects the WASM runtime, and this
// suite says nothing about it.
#![cfg(all(feature = "native-runtime", not(feature = "wasm-runtime")))]

//! The native runtime's own controls, through the exported entry points: the
//! host-driven fast-forward, the sound top-up, the game's reset, and an unload
//! that joins and can be repeated.
//!
//! The game is the fixture of `tests/lifecycle.rs`: a real RGSS1 folder whose
//! script paints the screen, updates once per frame and writes the number of
//! frames it ran into the frontend's save directory. That counter is what tells
//! the engine's steps apart from the pictures the frontend was shown:
//!
//! - **fast-forward** (`susanoo_libretro_fast`): with 1 in 4 presented, four
//!   `retro_run` calls must run about sixteen game frames and show four
//!   pictures — the game's own loop, input and clock every step, the picture
//!   thinned out (`graphics_host::set_fast_forward`);
//! - **the audio top-up** (`susanoo_libretro_audio_more`): a batch of exactly
//!   the frames it was asked for reaches the frontend's audio callback, capped
//!   at a quarter second;
//! - **reset** (`retro_reset`): the game restarts its script at the next frame
//!   boundary (F12's path), without a second `retro_load_game`;
//! - **unload**: the engine's thread is joined and the call can be repeated; the
//!   native runtime then refuses another game (its Ruby VM is single use).
//!
//! Each test drives one game, and CRuby runs once per process, so these are run
//! with nextest (one process per test) and an offscreen GPU adapter:
//!
//! ```text
//! LD_LIBRARY_PATH=/run/opengl-driver/lib \
//!   cargo nextest run -p susanoo-libretro --run-ignored all
//! ```

use std::ffi::{CString, c_char, c_void};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

mod fixture;

use fixture::Game;

use susanoo_libretro::abi::{
    AudioSample, AudioSampleBatch, GameGeometry, GameInfo, InputPoll, InputState, VideoRefresh,
    environment, pixel_format,
};
use susanoo_libretro::{
    retro_deinit, retro_init, retro_load_game, retro_reset, retro_run, retro_set_audio_sample,
    retro_set_audio_sample_batch, retro_set_environment, retro_set_input_poll,
    retro_set_input_state, retro_set_video_refresh, retro_unload_game, susanoo_libretro_audio_more,
    susanoo_libretro_fast, susanoo_libretro_set_data_dir,
};

/// The game: a filled screen, one frame per `Graphics.update`, and the number of
/// frames it ran in the save directory. It never stops by itself.
///
/// The counter is written beside and renamed over, so a reader never sees the
/// half-written "wb" file (the test reads it between frames).
const SCRIPT: &str = r#"
dir = System.data_directory
bitmap = Bitmap.new(64, 48)
bitmap.fill_rect(0, 0, 64, 48, Color.new(32, 96, 160))
sprite = Sprite.new
sprite.bitmap = bitmap
n = 0
loop do
  Graphics.update
  n += 1
  tmp = File.join(dir, "frames.tmp")
  File.open(tmp, "wb") { |f| f.write(n.to_s) }
  File.rename(tmp, File.join(dir, "frames.txt"))
end
"#;

static SAVE_DIR: OnceLock<CString> = OnceLock::new();
static SYSTEM_DIR: OnceLock<CString> = OnceLock::new();
static SHUTDOWN: AtomicBool = AtomicBool::new(false);

/// The pictures the video callback received, and the sound frames the batch
/// callback did.
static FRAMES: AtomicU64 = AtomicU64::new(0);
static AUDIO_FRAMES: AtomicU64 = AtomicU64::new(0);

unsafe extern "C" fn env(cmd: u32, data: *mut c_void) -> bool {
    match cmd {
        environment::GET_SAVE_DIRECTORY => {
            // SAFETY: the command's contract is `const char **`.
            unsafe { *(data as *mut *const c_char) = SAVE_DIR.get().unwrap().as_ptr() };
            true
        }
        environment::GET_SYSTEM_DIRECTORY => {
            // SAFETY: as above.
            unsafe { *(data as *mut *const c_char) = SYSTEM_DIR.get().unwrap().as_ptr() };
            true
        }
        environment::SET_PIXEL_FORMAT => {
            // SAFETY: the command's contract is `enum retro_pixel_format *`.
            let format = unsafe { *(data as *const u32) };
            format == pixel_format::XRGB8888
        }
        environment::SET_GEOMETRY => {
            // SAFETY: the command's contract is `struct retro_game_geometry *`.
            let _ = unsafe { *(data as *const GameGeometry) };
            true
        }
        environment::SHUTDOWN => {
            SHUTDOWN.store(true, Ordering::SeqCst);
            true
        }
        _ => false,
    }
}

unsafe extern "C" fn video(_data: *const c_void, _w: u32, _h: u32, _pitch: usize) {
    FRAMES.fetch_add(1, Ordering::SeqCst);
}

unsafe extern "C" fn silence(_left: i16, _right: i16) {}

unsafe extern "C" fn audio_batch(_samples: *const i16, frames: usize) -> usize {
    AUDIO_FRAMES.fetch_add(frames as u64, Ordering::SeqCst);
    frames
}

unsafe extern "C" fn poll() {}

unsafe extern "C" fn input_state(_port: u32, _device: u32, _index: u32, _id: u32) -> i16 {
    0
}

/// The frames the game's own script ran (`Graphics.update` returned for each of
/// them, drawn or not).
fn frames(game: &Game) -> u64 {
    std::fs::read_to_string(game.save.join("frames.txt"))
        .unwrap_or_default()
        .trim()
        .parse()
        .unwrap_or(0)
}

/// Stops the game when the test ends, **including when it fails**: CRuby runs
/// once per process, so a core left loaded keeps the engine's thread alive and
/// the test process would not exit. Declared after the fixture, so it is dropped
/// before the game's folder is removed.
struct Unloaded;

impl Drop for Unloaded {
    fn drop(&mut self) {
        retro_unload_game();
        retro_deinit();
    }
}

/// Installs the frontend's callbacks, names the directories and loads the game.
fn boot(game: &Game) {
    SAVE_DIR
        .set(CString::new(game.save.to_string_lossy().as_ref()).unwrap())
        .ok();
    SYSTEM_DIR
        .set(CString::new(game.system.to_string_lossy().as_ref()).unwrap())
        .ok();
    // SAFETY: the frontend's callbacks, installed before `retro_init`.
    unsafe { retro_set_environment(env) };
    unsafe { retro_set_video_refresh(video as VideoRefresh) };
    unsafe { retro_set_audio_sample(silence as AudioSample) };
    unsafe { retro_set_audio_sample_batch(audio_batch as AudioSampleBatch) };
    unsafe { retro_set_input_poll(poll as InputPoll) };
    unsafe { retro_set_input_state(input_state as InputState) };
    retro_init();
    let data = CString::new(game.root.join("engine-data").to_string_lossy().as_ref()).unwrap();
    // SAFETY: a NUL-terminated absolute path, read only for the call.
    unsafe { susanoo_libretro_set_data_dir(data.as_ptr()) };
    let info = GameInfo {
        path: game.ini.as_ptr(),
        data: std::ptr::null(),
        meta: std::ptr::null(),
        size: 0,
    };
    // SAFETY: a live `retro_game_info` whose path lives in `game`.
    assert!(unsafe { retro_load_game(&info) }, "the game loads");
}

fn run(runs: u32) {
    for _ in 0..runs {
        retro_run();
    }
}

/// A host-driven fast-forward steps the game several times per presented
/// picture, and turning it off gives the picture back at once.
#[test]
#[ignore = "requires an offscreen GPU adapter (run it with --run-ignored all, see the module docs)"]
fn fast_forward_steps_the_game_without_drawing_every_frame() {
    let game = Game::build("native-fast", SCRIPT);
    boot(&game);
    let _unloaded = Unloaded;

    // The baseline: one step per run and one picture per run.
    let before = frames(&game);
    let pictures = FRAMES.load(Ordering::SeqCst);
    run(4);
    let slow = frames(&game) - before;
    assert!(
        (3..=6).contains(&slow),
        "a plain frame is one game step, got {slow}"
    );
    assert_eq!(
        FRAMES.load(Ordering::SeqCst) - pictures,
        4,
        "one picture per run"
    );

    // 1 in 4 presented: the game steps four times for each picture, so four
    // runs are about sixteen steps and still four pictures.
    assert_eq!(susanoo_libretro_fast(4), 0);
    let before = frames(&game);
    let pictures = FRAMES.load(Ordering::SeqCst);
    run(4);
    let fast = frames(&game) - before;
    assert!(
        (12..=20).contains(&fast),
        "four runs at 1 in 4 present roughly sixteen steps, got {fast}"
    );
    assert_eq!(
        FRAMES.load(Ordering::SeqCst) - pictures,
        4,
        "still one picture per run: only the game's own steps are thinned"
    );

    // Off again: the picture comes back at once.
    assert_eq!(susanoo_libretro_fast(0), 0);
    let before = frames(&game);
    let pictures = FRAMES.load(Ordering::SeqCst);
    run(4);
    let back = frames(&game) - before;
    assert!(
        (3..=6).contains(&back),
        "fast-forward off is one step a run again, got {back}"
    );
    assert_eq!(FRAMES.load(Ordering::SeqCst) - pictures, 4);

    retro_unload_game();
    retro_deinit();
}

/// The sound top-up sends exactly the frames it was asked for, and no more than
/// a quarter second at once.
#[test]
#[ignore = "requires an offscreen GPU adapter (run it with --run-ignored all, see the module docs)"]
fn the_audio_top_up_sends_the_frames_asked_for() {
    let game = Game::build("native-audio", SCRIPT);
    boot(&game);
    let _unloaded = Unloaded;
    run(1);

    let before = AUDIO_FRAMES.load(Ordering::SeqCst);
    assert_eq!(susanoo_libretro_audio_more(480), 480);
    assert_eq!(
        AUDIO_FRAMES.load(Ordering::SeqCst) - before,
        480,
        "the batch callback got the frames asked for"
    );
    assert_eq!(susanoo_libretro_audio_more(0), 0, "nothing was asked for");
    // The cap: a quarter of the mixer's rate, never the whole second asked for.
    assert_eq!(
        susanoo_libretro_audio_more(48_000),
        12_000,
        "at most a quarter second at once"
    );

    retro_unload_game();
    retro_deinit();
}

/// `retro_reset` restarts the game's script at its next frame boundary, and the
/// same game keeps running: no second load, no shutdown.
#[test]
#[ignore = "requires an offscreen GPU adapter (run it with --run-ignored all, see the module docs)"]
fn a_reset_restarts_the_script_without_a_second_load() {
    let game = Game::build("native-reset", SCRIPT);
    boot(&game);
    let _unloaded = Unloaded;
    run(10);
    let before = frames(&game);
    assert!(before >= 8, "the game ran its frames: {before}");

    retro_reset();
    run(6);
    let after = frames(&game);
    assert!(
        after < before && after <= 6,
        "the script restarted at its next frame boundary: {before} -> {after}"
    );
    assert!(
        !SHUTDOWN.load(Ordering::SeqCst),
        "a reset is not the end of the game"
    );

    // The game goes on after the reset: its picture keeps coming.
    let pictures = FRAMES.load(Ordering::SeqCst);
    run(3);
    assert_eq!(
        FRAMES.load(Ordering::SeqCst) - pictures,
        3,
        "one picture per run after the reset"
    );

    retro_unload_game();
    retro_deinit();
}

/// `retro_unload_game` joins the engine's thread, can be repeated, and leaves
/// the process unable to start a second game (the native VM is single use).
#[test]
#[ignore = "requires an offscreen GPU adapter (run it with --run-ignored all, see the module docs)"]
fn unload_joins_the_engine_and_is_repeatable() {
    let game = Game::build("native-unload", SCRIPT);
    boot(&game);
    let _unloaded = Unloaded;
    run(3);

    retro_unload_game();
    retro_unload_game();
    let info = GameInfo {
        path: game.ini.as_ptr(),
        data: std::ptr::null(),
        meta: std::ptr::null(),
        size: 0,
    };
    // The native runtime: CRuby's cleanup is final, so nothing may start a
    // second VM in this process.
    // SAFETY: the same live game info the load used.
    assert!(
        !unsafe { retro_load_game(&info) },
        "the native runtime refuses a second game in one process"
    );
    retro_deinit();
}
